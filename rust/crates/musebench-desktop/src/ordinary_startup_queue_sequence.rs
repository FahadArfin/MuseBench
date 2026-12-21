use super::*;
use crate::ordinary_startup_view::settings_routes::mobile::MobileReceipt;
use musebench_platform::{
    ordinary_profile::{QueueResumeState, SavedExecReview, SavedQueueSequence},
    process::SavedRestrictedConnection,
};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
#[derive(Default)]
struct Progress {
    owner: Option<Selection>,
    chat: bool,
    pause: AtomicBool,
    cancel: AtomicBool,
    started: AtomicUsize,
    completed: AtomicUsize,
}
#[derive(Default)]
pub(super) struct SequenceUi {
    review: Option<(Arc<SavedRestrictedConnection>, SavedQueueSequence)>,
    token: Arc<()>,
    show_context: bool,
    current: Option<Arc<Progress>>,
    mobile_stop: Option<MobileReceipt>,
    page: usize,
    viewed: usize,
}
impl Drop for SequenceUi {
    fn drop(&mut self) {
        if let Some(progress) = &self.current {
            progress.cancel.store(true, Ordering::Release);
            progress.pause.store(true, Ordering::Release);
        }
    }
}
impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn mobile_stop_queue(
        &mut self,
        target: &Selection,
        receipt: &MobileReceipt,
    ) -> Result<bool, &'static str> {
        let sequence = &mut self.prompt_queue.sequence;
        let Some(progress) = &sequence.current else {
            return Ok(false);
        };
        if progress.owner.as_ref() != Some(target) || sequence.mobile_stop.is_some() {
            return Err("Review the active prompt queue on your desktop.");
        }
        sequence.mobile_stop = Some(receipt.clone());
        progress.pause.store(true, Ordering::Release);
        progress.cancel.store(true, Ordering::Release);
        Ok(true)
    }

    pub(super) fn queue_sequence_controls(
        &self,
        busy: bool,
        q: &SavedQueue,
        cx: &mut Context<Self>,
    ) -> Div {
        let ui = &self.prompt_queue.sequence;
        if let Some(s) = &ui.current {
            let pause = s.clone();
            let stop = s.clone();
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .child(format!(
                    "{} completed · {} started",
                    s.completed.load(Ordering::Acquire),
                    s.started.load(Ordering::Acquire)
                ))
                .child(
                    Button::new("ordinary.saved.queue.sequence.pause")
                        .label(if s.chat {
                            "Later prompts stay paused"
                        } else {
                            "Pause after this Plan"
                        })
                        .on_activate(
                            s.chat || s.pause.load(Ordering::Acquire),
                            cx.listener(move |_, _, _, cx| {
                                pause.pause.store(true, Ordering::Release);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.queue.sequence.cancel")
                        .label(if s.chat {
                            "Stop this Chat and pause queue"
                        } else {
                            "Stop current Plan and pause queue"
                        })
                        .on_activate(
                            s.cancel.load(Ordering::Acquire),
                            cx.listener(move |_, _, _, cx| {
                                stop.pause.store(true, Ordering::Release);
                                stop.cancel.store(true, Ordering::Release);
                                cx.notify();
                            }),
                        ),
                );
        }
        if let Some((_, review)) = &ui.review {
            if let Some(input) = review.reviewed_chat() {
                let step = &review.steps()[0];
                let context_token = ui.token.clone();
                let confirm_token = ui.token.clone();
                let cancel_token = ui.token.clone();
                let mut panel = div().flex().flex_col().gap_2()
                    .child("Review one queued Chat")
                    .child(format!("Workspace · {}", input.workspace_root))
                    .child(format!("{} · {} reasoning · {} budget · up to {} steps and {} minutes",
                        step.model.as_deref().unwrap_or("Default model"), step.reasoning, step.budget,
                        step.steps, step.minutes))
                    .child("Ask me · Muse can read and edit workspace files and use web search. Shell commands are disabled.")
                    .child(format!("Only this Chat will run. Later entries stay paused and require a new review. Remaining entries · {}",review.unreviewed_count()))
                    .child(div().id("ordinary.saved.queue.chat.text").max_h(px(200.)).overflow_y_scroll().child(step.text.clone()))
                    .child(Button::new("ordinary.saved.queue.chat.context")
                        .label(if ui.show_context {"Hide prepared prompt"} else {"Read prepared prompt and context"})
                        .on_activate(busy, cx.listener(move |this, _, _, cx| {
                            let ui = &mut this.prompt_queue.sequence;
                            if Arc::ptr_eq(&ui.token, &context_token) {
                                ui.show_context = !ui.show_context;
                                cx.notify();
                            }
                        })));
                if ui.show_context {
                    panel = panel.child(
                        div()
                            .id("ordinary.saved.queue.chat.prompt")
                            .max_h(px(260.))
                            .overflow_y_scroll()
                            .child(input.prompt.clone()),
                    );
                }
                return panel
                    .child(
                        Button::new("ordinary.saved.queue.chat.confirm")
                            .label("Send only this Chat with restricted Muse")
                            .on_activate(
                                busy || !review.matches_review(q),
                                cx.listener(move |this, _, w, cx| {
                                    this.start_queue_sequence(&confirm_token, true, w, cx);
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.saved.queue.chat.cancel")
                            .label("Cancel")
                            .on_activate(
                                busy,
                                cx.listener(move |this, _, _, cx| {
                                    if Arc::ptr_eq(&this.prompt_queue.sequence.token, &cancel_token)
                                    {
                                        this.prompt_queue.sequence = Default::default();
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
            }
            let steps = review.steps();
            let confirm_token = ui.token.clone();
            let previous_token = ui.token.clone();
            let next_token = ui.token.clone();
            let cancel_token = ui.token.clone();
            let page = ui.page.min(steps.len().saturating_sub(1));
            let step = &steps[page];
            let total_steps: usize = steps.iter().map(|s| usize::from(s.steps)).sum();
            let total_minutes: usize = steps.iter().map(|s| usize::from(s.minutes)).sum();
            let mut panel=div().flex().flex_col().gap_2()
                .child(format!("Resume {} queued Plans · up to {total_steps} steps and {total_minutes} minutes of model work",steps.len()))
                .child(format!("Plan {} of {} · {} · {} reasoning · {} steps, {} minutes",page+1,steps.len(),step.model.as_deref().unwrap_or("default model"),step.reasoning,step.steps,step.minutes))
                .child(format!("Saved approval · Ask · Budget · {}", step.budget))
                .child("Each Plan can read files and search. Writes, shell commands and web tools are disabled.")
                .child(step.text.clone())
                .child("Each completed response becomes part of this chat’s context for the next Plan.");
            if review.unreviewed_count() > 0 {
                panel = panel.child(format!(
                    "{} later queue entries will stay paused. Each Chat requires its own confirmation.",
                    review.unreviewed_count()
                ));
            }
            panel
                .child(
                    Button::new("ordinary.saved.queue.sequence.previous")
                        .label("Previous Plan")
                        .on_activate(
                            busy || page == 0,
                            cx.listener(move |this, _, _, cx| {
                                let ui = &mut this.prompt_queue.sequence;
                                if !Arc::ptr_eq(&ui.token, &previous_token) || ui.page != page {
                                    return;
                                }
                                ui.page = ui.page.saturating_sub(1);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.queue.sequence.next")
                        .label("Next Plan")
                        .on_activate(
                            busy || page + 1 == steps.len(),
                            cx.listener(move |this, _, _, cx| {
                                if !Arc::ptr_eq(&this.prompt_queue.sequence.token, &next_token)
                                    || this.prompt_queue.sequence.page != page
                                {
                                    return;
                                }
                                this.prompt_queue.sequence.page += 1;
                                this.prompt_queue.sequence.viewed = this
                                    .prompt_queue
                                    .sequence
                                    .viewed
                                    .max(this.prompt_queue.sequence.page + 1);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.queue.sequence.confirm")
                        .label("Resume reviewed Plans")
                        .on_activate(
                            busy || ui.viewed < steps.len() || !review.matches_review(q),
                            cx.listener(move |this, _, w, cx| {
                                this.start_queue_sequence(&confirm_token, false, w, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.queue.sequence.dismiss")
                        .label("Cancel")
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                if !Arc::ptr_eq(&this.prompt_queue.sequence.token, &cancel_token) {
                                    return;
                                }
                                this.prompt_queue.sequence = Default::default();
                                cx.notify();
                            }),
                        ),
                )
        } else if q.held
            && q.rows.first().is_some_and(|r| {
                matches!(r.mode.as_str(), "plan" | "chat")
                    && r.delivery == "ready"
                    && !r.attachments
                    && !r.reviewed_context
                    && r.workflow.is_none()
                    && r.handoff_from.is_none()
            })
            && self
                .local_cli
                .queue_connection()
                .is_some_and(|c| c.is_connected())
        {
            let q = q.clone();
            let chat = q.rows[0].mode == "chat";
            self.queue_receipt_controls(&q, cx).child(
                Button::new("ordinary.saved.queue.sequence.review")
                    .label(if chat {
                        "Review next Chat only…"
                    } else {
                        "Review queue to resume…"
                    })
                    .on_activate(
                        busy || self.local_cli.preview_blocked(),
                        cx.listener(move |this, _, w, cx| {
                            this.review_queue_sequence(q.clone(), w, cx)
                        }),
                    ),
            )
        } else {
            self.queue_receipt_controls(q, cx)
        }
    }

    fn queue_receipt_controls(&self, q: &SavedQueue, cx: &mut Context<Self>) -> Div {
        if !q.held && !q.rows.iter().any(|row| row.delivery != "ready")
            && !self.muse_requires_recovery()
        {
            return div();
        }
        let review = q.clone();
        let owner = self.cli_target();
        let snapshot = self.prompt_queue.snapshot.clone();
        div().flex().flex_col().gap_2()
            .child("Check the latest saved run after an interrupted queue. Checking never sends a prompt.")
            .child(Button::new("ordinary.saved.queue.check-run")
                .label("Check last saved run")
                .on_activate(!self.can_check_queue_receipt(), cx.listener(move |this, _, w, cx| {
                    if this.cli_target() != owner
                        || !Arc::ptr_eq(&snapshot, &this.prompt_queue.snapshot)
                    { return; }
                    this.check_queue_receipt(review.clone(), w, cx);
                })))
    }

    fn can_check_queue_receipt(&self) -> bool {
        !self.busy()
            && !self.closing
            && !self.organizing()
            && self.section == Section::Code
            && !self.local_cli.connected_muse()
            && !self.plan.open()
            && !self.gallery.open()
            && !self.project_preview.active()
            && self.feedback.is_none()
            && !self.session_browser_open()
            && !self.workspace_tools_open()
            && self.prompt_queue.visible
            && self.prompt_queue.handoff.is_none()
            && self.prompt_queue.image.is_none()
            && self.prompt_queue.edit.is_none()
            && self.prompt_queue.sequence.current.is_none()
            && self.prompt_queue.sequence.review.is_none()
    }

    fn check_queue_receipt(&mut self, review: SavedQueue, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_check_queue_receipt()
            || !w.is_visible() || !w.is_window_active()
            || self.prompt_queue.dirty(w, cx)
            || self.composer.needs_review(w, cx)
            || !self.prompt_queue.review.as_ref().is_some_and(|q| q.same_review(&review))
        { return; }
        let Some(owner) = self.cli_target() else { return };
        let Some(task) = owner.task_id.clone() else { return };
        let project = owner.project_id.clone();
        let profile = self.saved.profile.clone();
        let source = profile.clone();
        let snapshot = self.prompt_queue.snapshot.clone();
        self.loading = true;
        self.prompt_queue.notice = "Checking the saved run and queue…".into();
        let job = cx.background_executor().spawn(async move {
            let deadline = || Instant::now() + Duration::from_secs(8);
            let result = (|| {
                let current = OrdinarySavedNavigation::review_queue(source.clone(), &project, &task, deadline())?;
                if !current.same_review(&review) { return Err(ColdComposerError::Stale); }
                let receipt = SavedExecReview::latest(source.clone(), &project, &task, deadline())?;
                let queue = OrdinarySavedNavigation::review_queue(source, &project, &task, deadline());
                Ok::<_, ColdComposerError>((receipt, queue))
            })();
            result
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.loading = false;
                if this.closing || this.section != Section::Code
                    || this.cli_target().as_ref() != Some(&owner)
                    || !this.prompt_queue.visible
                    || !Arc::ptr_eq(&snapshot, &this.prompt_queue.snapshot)
                    || !Arc::ptr_eq(&profile, &this.saved.profile)
                { cx.notify(); return; }
                match result {
                    Ok((receipt, queue)) => {
                        let notice = match receipt {
                            Some(receipt) => {
                                let cleanup = if receipt.cleanup_confirmed { "confirmed" } else { "unknown" };
                                let mut message = format!("Last saved Muse run · acceptance {} · result {} · cleanup {cleanup}.",
                                    receipt.acceptance, receipt.result);
                                if receipt.acceptance == "unknown" || receipt.result == "unknown" || !receipt.cleanup_confirmed {
                                    message.push_str(" The outcome remains uncertain. Check the session before creating another request.");
                                } else {
                                    message.push_str(" Review the current queue before sending another prompt.");
                                }
                                message
                            }
                            None => "No saved Muse run found for this chat. Review the current queue before sending.".into(),
                        };
                        let queue_verified = queue.is_ok();
                        this.prompt_queue.replace_review(queue.ok(), cx);
                        this.prompt_queue.notice = if queue_verified { notice }
                            else { format!("{notice} The queue readback could not be verified. Refresh the queue.") };
                        this.composer.detach();
                        this.read_history(false, w, cx);
                    }
                    Err(_) => {
                        this.prompt_queue.notice = "Could not verify the saved run and queue. Refresh the queue before checking again.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn can_review_single_plan(&self) -> bool {
        self.can_resume_queue() && self.prompt_queue.sequence.review.is_none()
            && self.prompt_queue.image.is_none()
    }

    fn can_resume_queue(&self) -> bool {
        !self.busy()
            && !self.closing
            && !self.organizing()
            && self.section == Section::Code
            && !self.local_cli.preview_blocked()
            && !self.plan.open()
            && !self.gallery.open()
            && !self.project_preview.active()
            && self.feedback.is_none()
            && !self.session_browser_open()
            && !self.workspace_tools_open()
            && self.prompt_queue.visible
            && !self.prompt_queue.unknown
            && self.prompt_queue.handoff.is_none()
            && self.prompt_queue.edit.is_none()
            && self.prompt_queue.sequence.current.is_none()
    }
    fn review_queue_sequence(&mut self, q: SavedQueue, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_resume_queue()
            || self.prompt_queue.sequence.review.is_some()
            || self.prompt_queue.dirty(w, cx)
            || self.composer.needs_review(w, cx)
        {
            return;
        }
        let Some(conn) = self.local_cli.queue_connection() else {
            return;
        };
        let Some(target) = self.cli_target() else {
            return;
        };
        let Some(t) = target.task_id else { return };
        let p = target.project_id;
        let profile = self.saved.profile.clone();
        let review_profile = profile.clone();
        let review_project = p.clone();
        let review_task = t.clone();
        let review_snapshot = self.prompt_queue.snapshot.clone();
        let chat = q.rows.first().is_some_and(|head| head.mode == "chat");
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            if chat {
                SavedQueueSequence::load_chat_head(profile, &p, &t, &q, deadline)
            } else {
                SavedQueueSequence::load(profile, &p, &t, &q, deadline)
            }
        });
        cx.spawn(async move |this,cx| {
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                this.loading=false;
                // A failed read is just as owner-bound as a successful one.
                // Do not overwrite another queue's notice after navigation.
                if this.closing || this.section != Section::Code || !this.prompt_queue.visible
                    || !Arc::ptr_eq(&review_snapshot, &this.prompt_queue.snapshot)
                    || !Arc::ptr_eq(&review_profile, &this.saved.profile)
                    || !this.cli_target().is_some_and(|target| target.project_id == review_project
                        && target.task_id.as_deref() == Some(review_task.as_str()))
                    || !this.local_cli.queue_connection().as_ref().is_some_and(|current| Arc::ptr_eq(current, &conn) && current.is_connected())
                {
                    cx.notify();
                    return;
                }
                if let Ok(review)=result {
                    if this.can_resume_queue()
                        && this.local_cli.queue_connection().as_ref().is_some_and(|c| Arc::ptr_eq(c,&conn) && c.is_connected())
                        && this.cli_target().is_some_and(|t| t.project_id == review.project_id() && t.task_id.as_deref() == Some(review.task_id()))
                        && this.prompt_queue.review.as_ref().is_some_and(|q| review.matches_review(q)) {
                        let ui = &mut this.prompt_queue.sequence;
                        *ui = Default::default();
                        ui.review = Some((conn,review));
                        ui.viewed = 1;
                        this.prompt_queue.notice.clear();
                    } else {
                        this.prompt_queue.notice = "The selected queue or connection changed. Refresh before reviewing again.".into();
                    }
                } else {
                    this.prompt_queue.notice = if chat {
                        "Refresh the queue and check the first Chat. Only ready text with Ask me approval can resume here."
                    } else {
                        "The saved queue changed or its first Plan is unavailable for consecutive delivery."
                    }.into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn start_queue_sequence(
        &mut self,
        token: &Arc<()>,
        chat: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_resume_queue()
            || !Arc::ptr_eq(token, &self.prompt_queue.sequence.token)
            || self.prompt_queue.dirty(w, cx)
            || self.composer.needs_review(w, cx)
        {
            return;
        }
        if self
            .prompt_queue
            .sequence
            .review
            .as_ref()
            .is_none_or(|(_, s)| {
                self.prompt_queue.sequence.viewed < s.steps().len()
                    || chat != s.reviewed_chat().is_some()
            })
        {
            return;
        }
        let Some((conn, mut sequence)) = self.prompt_queue.sequence.review.take() else {
            return;
        };
        self.prompt_queue.sequence.token = Arc::new(());
        if !self
            .local_cli
            .queue_connection()
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(c, &conn) && c.is_connected())
            || !self
                .prompt_queue
                .review
                .as_ref()
                .is_some_and(|q| sequence.matches_review(q))
            || !self.cli_target().is_some_and(|t| {
                t.project_id == sequence.project_id()
                    && t.task_id.as_deref() == Some(sequence.task_id())
            })
        {
            self.prompt_queue.notice = "The selected chat or restricted connection changed.".into();
            cx.notify();
            return;
        }
        let state = Arc::new(Progress {
            owner: self.cli_target(),
            chat,
            ..Default::default()
        });
        let running = state.clone();
        self.prompt_queue.sequence.current = Some(state);
        self.loading = true;
        self.prompt_queue.writing = true;
        let profile = self.saved.profile.clone();
        let project = sequence.project_id().to_owned();
        let task = sequence.task_id().to_owned();
        let started = Instant::now();
        let watch = running.clone();
        let watched_connection = conn.clone();
        let completion = running.clone();
        cx.spawn(async move |this, cx| {
            let mut old = (0, 0);
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let now = (
                    watch.started.load(Ordering::Acquire),
                    watch.completed.load(Ordering::Acquire),
                );
                if !this
                    .update(cx, |this, cx| {
                        let active = this
                            .prompt_queue
                            .sequence
                            .current
                            .as_ref()
                            .is_some_and(|p| Arc::ptr_eq(p, &watch));
                        if active
                            && (this.closing
                                || this.section != Section::Code
                                || this.cli_target().as_ref() != watch.owner.as_ref()
                                || !this.local_cli.queue_connection().is_some_and(|c| {
                                    Arc::ptr_eq(&c, &watched_connection) && c.is_connected()
                                }))
                        {
                            watch.pause.store(true, Ordering::Release);
                            watch.cancel.store(true, Ordering::Release);
                            return false;
                        }
                        if active && now != old {
                            cx.notify();
                        }
                        active
                    })
                    .unwrap_or(false)
                {
                    break;
                }
                old = now;
            }
        })
        .detach();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now()+Duration::from_secs(8);
            let progress = |completed: bool| {
                if completed {running.completed.fetch_add(1,Ordering::AcqRel);}else{running.started.fetch_add(1,Ordering::AcqRel);}
            };
            let result = if chat {
                sequence.submit_reviewed_chat(&conn,deadline,&running.pause,&running.cancel,progress)
            } else {
                match sequence.retained_resume(&conn,deadline) {
                    Ok(grant) => grant.submit(&running.pause,&running.cancel,progress),
                    Err(_) => Ok(QueueResumeState::Changed),
                }
            };
            let confirmed = matches!(&result, Ok(QueueResumeState::Complete | QueueResumeState::Paused | QueueResumeState::ReadyForReview));
            let uncertain = matches!(&result, Ok(QueueResumeState::Unconfirmed)) || result.is_err();
            // Retire the connection even if the window disappears before the
            // completion callback can fence its UI state.
            if uncertain {
                conn.disconnect();
            }
            let notice=match result {
                Ok(QueueResumeState::Complete) if sequence.unreviewed_count() > 0 =>
                    "Reviewed work complete. Later prompts are paused. Review the next entry to continue.",
                Ok(QueueResumeState::Complete) if chat => "Reviewed Chat complete.",
                Ok(QueueResumeState::Complete)=>"Reviewed queue complete.",
                Ok(QueueResumeState::Paused)=>"Queue paused.",
                Ok(QueueResumeState::ReadyForReview)=>"Queue paused. The next reviewed prompt was not accepted and can be reviewed again.",
                Ok(QueueResumeState::Changed)=>"Queue paused because the reviewed source changed.",
                Ok(QueueResumeState::Unconfirmed)|Err(_)=>"Queue paused. Check the most recent run before resuming.",
            };
            let queue = OrdinarySavedNavigation::review_queue(
                profile,
                &project,
                &task,
                Instant::now() + Duration::from_secs(8),
            )
            .ok();
            (notice, queue, confirmed, uncertain, conn)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (notice, queue, confirmed, uncertain, conn) = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if !this
                    .prompt_queue
                    .sequence
                    .current
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, &completion))
                {
                    return;
                }
                this.prompt_queue.sequence.current = None;
                if uncertain {
                    conn.disconnect();
                    this.local_cli.fence_uncertain_queue();
                }
                if let Some(receipt) = this.prompt_queue.sequence.mobile_stop.take() {
                    conn.disconnect();
                    this.local_cli.retire_disconnected_access();
                    if confirmed {
                        receipt.completed();
                    } else {
                        receipt.unknown();
                    }
                }
                this.loading = false;
                this.prompt_queue.writing = false;
                if this.closing
                    || this.section != Section::Code
                    || this.cli_target().as_ref() != completion.owner.as_ref()
                {
                    cx.notify();
                    return;
                }
                this.status = format!(
                    "{notice} {} completed in {}s.",
                    completion.completed.load(Ordering::Acquire),
                    started.elapsed().as_secs()
                );
                this.composer.detach();
                this.read_history(false, w, cx);
                this.prompt_queue.replace_review(queue, cx);
                this.prompt_queue.notice = this.status.clone();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
