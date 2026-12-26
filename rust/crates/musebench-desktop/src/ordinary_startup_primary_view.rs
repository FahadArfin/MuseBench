fn retire_sent_followup(same_editor: bool, same_text: bool, composing: bool, unconfirmed: bool) -> bool {
    same_editor && same_text && !composing && !unconfirmed
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn sent_followup_keeps_newer_text_and_unconfirmed_delivery() {
    assert!(retire_sent_followup(true, true, false, false));
    assert!(!retire_sent_followup(true, false, false, false));
    assert!(!retire_sent_followup(false, true, false, false));
    assert!(!retire_sent_followup(true, true, true, false));
    assert!(!retire_sent_followup(true, true, false, true));
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn owns_connected_input(&self, field: &Entity<TextareaState>) -> bool {
        self.local_cli.live.primary.editor.as_ref().is_some_and(|editor| editor.input == *field)
    }
    pub(in crate::ordinary_startup_view) fn connected_voice_target(&self)->Option<Entity<TextareaState>> {
        if !self.active_message_editor() || self.local_cli.live.owners.as_ref()?.owned_turn.is_some(){return None;}
        Some(self.local_cli.live.primary.editor.as_ref()?.input.clone())
    }
    pub(super) fn active_message_editor(&self) -> bool {
        self.section == crate::ordinary_startup_view::Section::Code
            && !self.closing && !self.opening && !self.navigation.writing && !self.organizing() && !self.workspace_tools_open() && self.feedback.is_none() && !self.plan.open() && !self.project_preview.active() && !self.has_full_view()
            && self.document_viewer.is_none() && !self.gallery.open() && !self.session_browser_open() && !self.context_review_open()
            && !self.local_cli.running && !self.local_cli.live.primary.uncertain
            && self.local_cli.live.owners.as_ref().is_some_and(|owner| {
                !owner.needs_recovery && self.cli_target().is_some_and(|target| {
                    target.project_id == owner.peer.opened().project
                        && target.task_id.as_ref() == Some(&owner.peer.opened().task)
                })
            })
    }

    fn primary_draft_key(
        &mut self, field: &Entity<TextareaState>, key: &Keystroke, w: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if self.voice_in_progress() && (submit_key(self, key) || queue_key(key)) {
            return true;
        }
        if crate::ordinary_startup_view::composer::input::last_queue_key(key, field.read(cx).selected_range()) {
            return self.edit_last_connected_prompt(field, w, cx);
        }
        if key.key != "enter" || !self.active_message_editor()
            || self.local_cli.live.owners.as_ref().is_none_or(|o| o.owned_turn.is_some())
        { return false; }
        let Some(editor) = self.local_cli.live.primary.editor.as_ref().filter(|e| &e.input == field)
            else { return false };
        let value = field.read(cx).value();
        if queue_key(key) {
            if value.as_ref() != editor.saved.text() {
                self.local_cli.notice = "Save the follow-up before adding it to the paused queue.".into();
                cx.notify();
            } else {
                self.queue_primary_draft(w, cx);
            }
            return true;
        }
        if !submit_key(self, key) { return false; }
        // Enter only prepares the review. Sending still needs the visible
        // reviewed follow-up button, even if the draft was already reviewed.
        if editor.saved.submission_text_for(&value).is_some() {
            self.prepare_primary_draft(true, w, cx);
        }
        true
    }

    pub(super) fn primary_turn_controls(&self, cx: &mut Context<Self>) -> Div {
        let cli = &self.local_cli;
        let attempt = cli.attempt;
        let Some(owner) = &cli.live.owners else {
            return div();
        };
        let ui = &cli.live.primary;
        if self.cli_target().is_none_or(|t| {
            t.project_id != owner.peer.opened().project
                || t.task_id.as_ref() != Some(&owner.peer.opened().task)
        }) {
            return div();
        }
        if let Some(panel)=self.agent_panel(cx){return div().child(panel);}
        let held_by_muse = owner.peer.restored_queue_held();
        let can_queue = !owner.needs_recovery && !ui.uncertain && ui.editor.is_none();
        let show_queue = ui.queue_composer.is_some() || can_queue && owner.owned_turn.is_some();
        if ui.pending.is_some() {
            let mut out = div()
                .flex()
                .flex_col()
                .gap_1()
                .child("Muse is working on the saved follow-up.");
            if let Some(editor) = &ui.editor {
                out = out.child("Follow-up text is held here. Copy any later edits before closing or reconnecting; the reviewed follow-up is being handled.")
                    .child(editor.keys.container().child(Textarea::new(&editor.input)
                        .accessibility_id("ordinary.primary.input")
                        .aria_label("Held follow-up text").readonly(true)));
            }
            if show_queue {
                out = out.child(self.render_live_queue(can_queue, cx));
            }
            if !ui.streaming.is_empty() {
                out = out.child(div().id("ordinary.primary.streaming").max_h(px(240.)).overflow_y_scroll()
                    .child(ui.streaming.clone()));
            }
            return out;
        }
        if show_queue {
            return self.render_live_queue(can_queue, cx);
        }
        if owner.needs_recovery || ui.uncertain || owner.owned_turn.is_some() {
            return if let Some(editor) = &ui.editor {
                div().flex().flex_col().gap_1()
                    .child("Copy any unsaved typing before closing the follow-up editor.")
                    .child(editor.keys.container().child(Textarea::new(&editor.input)
                        .accessibility_id("ordinary.primary.input")
                        .aria_label("Connected chat message").readonly(true)))
                    .child(self.discard_primary_editor(cli.running || editor.keys.pending(), cx))
            } else {
                div()
            };
        }
        let disabled = cli.running || self.navigation.writing || self.closing;
        let mut out = div().flex().flex_col().gap_1();
        let Some(e) = &ui.editor else {
            out = out.child(
                Button::new("ordinary.primary.open")
                    .label("Compose a follow-up")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| v.edit_primary_draft(w, cx)),
                    ),
            ).child(Button::new("ordinary.primary.queue.review")
                .label("Review first queued chat")
                .on_activate(disabled, cx.listener(move |v, _, _, cx| v.review_primary_queue(attempt, QueueRequest::First, cx))))
            .child(Button::new("ordinary.primary.queue.list")
                .label("Choose a queued chat…")
                .on_activate(disabled, cx.listener(move |v, _, _, cx| v.review_primary_queue(attempt, QueueRequest::List, cx))));
            if ui.queue_root.is_none() {
                out = out.child(self.prompt_strip(disabled, cx));
            }
            if let Some(review) = &ui.queue_review {
                let token = ui.queue_review_token.clone();
                let message = format!("Queued chat {} · revision {}\n{}", review.position() + 1, review.revision(), review.text());
                out = out.child(div().id("ordinary.primary.queue.message").max_h(px(170.)).overflow_y_scroll()
                    .role(Role::Label).aria_value(message.clone()).child(message)).child(format!("{} · {} reasoning · {} context characters",
                    review.model(), review.reasoning(), review.context()["characters"]));
                for file in review.files() { out = out.child(format!("Source file: {file}")); }
                for image in review.image_names() { out = out.child(format!("Screenshot: {image}")); }
                for (_, page, note) in review.browser_notes() { out = out.child(format!("Browser note for {page}: {note}")); }
                out = out.child("Send only this message and keep the other prompts paused.")
                    .child(Button::new("ordinary.primary.queue.send").label("Send reviewed queued chat")
                    .on_activate(disabled || held_by_muse, cx.listener(move |v, _, _, cx| v.start_primary_queue(attempt, &token, cx))));
            }
            if ui.queue_choices.is_some() || ui.queue_review.is_some() {
                out = out.child(Button::new("ordinary.primary.queue.dismiss").label("Close queue review")
                    .on_activate(disabled, cx.listener(|v, _, _, cx| {
                        v.local_cli.live.primary.queue_review = None;
                        v.local_cli.live.primary.queue_choices = None;
                        cx.notify();
                    })));
            }
            return out;
        };
        let value = e.input.read(cx).value().to_string();
        let locked = disabled || e.keys.pending() || self.voice_in_progress();
        let input = e.input.clone();
        out=self.primary_attachment_controls(out,locked,cx);
        out=self.primary_file_controls(out,locked,cx);
        out = out
            .child(
                self.voice_editor(&e.input, e.keys.container().relative().child(Textarea::new(&e.input)
                    .accessibility_id("ordinary.primary.input")
                    .aria_label("Connected chat message")
                    .readonly(disabled).disabled(self.closing)).children(self.prompt_hint(&e.input,cx)), cx),
            )
            .children(self.live_voice_panel(&e.input,cx))
            .child({
                let mut controls=div().flex().justify_end().items_center().gap_1()
                    .children(self.live_mic(&e.input,locked,cx))
                    .children(self.cancel_dictation_button(&e.input,cx));
                if value.trim().is_empty(){
                    controls=controls.children(self.conversation_button(&e.input,locked,cx)
                        .map(|b|Self::composer_transition(b,false,cx)));
                } else if !self.voice_in_progress() && ui.review.as_ref().is_none_or(|r|r.draft_text()!=value){
                    let review=Button::new("ordinary.primary.review").primary()
                        .icon(crate::ordinary_startup_view::ShellIcon::ArrowUp).rounded_full().w(px(36.)).h(px(36.))
                        .tooltip("Review follow-up").accessibility_label("Review follow-up")
                        .on_activate(locked || e.saved.submission_text_for(&value).is_none(),
                            cx.listener(|v,_,w,cx|v.prepare_primary_draft(true,w,cx)));
                    controls=controls.child(Self::composer_transition(review,true,cx));
                }
                controls
            })
            .child(self.discard_primary_editor(locked, cx))
            .child(
                Button::new("ordinary.primary.save")
                    .label("Save follow-up draft")
                    .on_activate(
                        locked || value == e.saved.text(),
                        cx.listener(|v, _, w, cx| v.prepare_primary_draft(false, w, cx)),
                    ),
            )
            .child(Button::new("ordinary.primary.queue.last")
                .label("Edit last paused prompt \u{b7} Alt+Up")
                .on_activate(locked, cx.listener(move |v, _, w, cx| {
                    v.edit_last_connected_prompt(&input, w, cx);
                })))
            .child(Button::new("ordinary.primary.queue.add").label("Queue saved follow-up")
                .on_activate(locked || e.saved.submission_text_for(&value).is_none() || value != e.saved.text(),
                    cx.listener(|v, _, w, cx| v.queue_primary_draft(w, cx))));
        if let Some(r) = ui.review.as_ref().filter(|r| r.draft_text() == value) {
            if r.text() != value {
                out = out.child(r.text().to_owned());
            }
            out = out
                .child(format!(
                    "{} · {} reasoning · {} context characters",
                    r.model(),
                    r.reasoning(),
                    r.context()["characters"]
                ))
                .child(
                    Button::new("ordinary.primary.send")
                        .label("Send reviewed follow-up")
                        .on_activate(locked || held_by_muse, cx.listener(|v, _, w, cx| v.start_primary(w, cx))),
                );
        }
        out
    }
    fn discard_primary_editor(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("ordinary.primary.discard")
            .label("Close follow-up editor and discard unsaved typing")
            .on_activate(
                busy,
                cx.listener(|v, _, w, cx| {
                    if v.local_cli.live.primary.composing(w, cx) || v.local_cli.running { return; }
                    v.local_cli.live.primary.editor = None;
                    v.local_cli.live.primary.removal = None;
                    v.local_cli.live.primary.review = None;
                    v.keyboard.history.focus(w, cx);
                    cx.notify();
                }),
            )
    }
    fn edit_primary_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.active_message_editor() || crate::ordinary_startup_view::native_composition() { return; }
        let prior_focus = w.focused(cx);
        let selected = self.selected.clone();
        let cli = &mut self.local_cli;
        if cli.running
            || cli.live.primary.editor.is_some() || cli.live.primary.queue_composer.is_some()
            || cli.live.primary.uncertain
            || self.navigation.writing
            || self.closing
        {
            return;
        }
        let Some(owner) = cli.live.owners.clone() else {
            return;
        };
        cli.live.primary.queue_review = None;
        cli.live.primary.queue_choices = None;
        let attempt = cli.attempt;
        cli.running = true;
        let job = cx.background_executor().spawn(async move {
            owner
                .saved
                .lock()
                .ok()?
                .review_primary_draft(&owner.peer, Instant::now() + Duration::from_secs(8))
                .ok()
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else {
                    return;
                };
                cli.running = false;
                if let Some(saved) = result {
                    let input = cx.new(|cx| TextareaState::new(w, cx).auto_grow(2, 6));
                    input.update(cx, |i, cx| {
                        i.set_value(saved.text().to_owned(), w, cx);
                        let end = i.value().len();
                        i.set_selected_range(end..end, cx);
                    });
                    let keys = InputKeys::new(&input, w, cx, Self::primary_draft_key);
                    let subscription = cx.subscribe_in(&input, w, move |this, field, event, w, cx| {
                        if matches!(event,InputEvent::Change){this.prompt_changed(&field,w,cx);}else if matches!(event,InputEvent::Blur){this.dismiss_prompt_hint(&field);}
                        if matches!(event, InputEvent::Change) {
                            if let Some(cli) = this.connection_runtime_mut(attempt) {
                                cli.live.primary.review = None;
                            }
                            cx.notify();
                        }
                    });
                    cli.live.primary.editor = Some(Editor {
                        files:None,
                        input: input.clone(),
                        keys,
                        saved: Arc::new(saved),
                        _subscription: subscription,
                    });
                    cli.notice.clear();
                    if this.local_cli.attempt == attempt && this.selected == selected
                        && this.active_message_editor() && w.is_window_active() && w.is_visible()
                        && (w.focused(cx).is_none() || w.focused(cx) == prior_focus)
                        && !crate::ordinary_startup_view::shortcuts::native_composition()
                    {
                        input.read(cx).focus_handle(cx).focus(w, cx);
                    }
                } else {
                    cli.notice =
                        "The retained chat or its original text draft is unavailable.".into();
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn prepare_primary_draft(&mut self, review: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.active_message_editor() { return; }
        let cli = &mut self.local_cli;
        if cli.running
            || cli.live.primary.uncertain
            || cli.live.primary.composing(w, cx)
            || self.navigation.writing
            || self.closing
        {
            return;
        }
        let Some(editor) = &cli.live.primary.editor else {
            return;
        };
        let Some(owner) = cli.live.owners.clone() else {
            return;
        };
        let text = editor.input.read(cx).value().to_string();
        let input_id = editor.input.entity_id();
        let saved = editor.saved.clone();
        cli.running = true;
        cli.live.primary.review = None;
        let attempt = cli.attempt;
        let until = Instant::now() + Duration::from_secs(12);
        let job = cx.background_executor().spawn(async move {
            let mut session = owner.saved_until(until)?;
            let saved = session.save_primary_draft(&owner.peer, &saved, &text, until)?;
            let turn = review.then(|| session.review_primary_turn(&owner.peer, until));
            Ok::<_, ColdComposerError>((saved, turn))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let foreground = this.local_cli.attempt == attempt;
                let Some(cli) = this.connection_runtime_mut(attempt) else { return };
                cli.running = false;
                let ui = &mut cli.live.primary;
                let Some(editor) = ui.editor.as_mut().filter(|e| e.input.entity_id() == input_id) else {
                    cx.notify();
                    return;
                };
                match result {
                    Ok((saved, turn)) => {
                        let interrupted = editor.input.read(cx).value().as_ref() != saved.text()
                            || editor.keys.composing(&editor.input, w, cx);
                        editor.files = None;
                        editor.saved = Arc::new(saved);
                        ui.review = None;
                        cli.notice = match turn {
                            _ if interrupted => "The earlier follow-up was saved. Review your latest edits before sending.",
                            _ if !foreground => "Follow-up draft saved. Review it when you return to the chat.",
                            None => "Follow-up draft saved.",
                            Some(Ok(turn)) => {
                                ui.review = Some(turn);
                                "Review the model and message before sending."
                            }
                            Some(Err(_)) => "The draft is saved. The current Muse session could not verify the requested model, workspace or context."
                        }.into();
                    }
                    Err(e) => {
                        ui.uncertain = matches!(e, ColdComposerError::Unknown);
                        cli.notice = "The saved draft changed or its save could not be confirmed. Review the selected chat again.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn start_primary(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let cli = &mut self.local_cli;
        if cli.running
            || cli.live.primary.uncertain
            || cli.live.primary.composing(w, cx)
            || self.navigation.writing
            || self.closing
        {
            return;
        }
        let Some(review) = cli.live.primary.review.take() else {
            return;
        };
        if cli
            .live
            .primary
            .editor
            .as_ref()
            .is_none_or(|e| e.input.read(cx).value().as_ref() != review.draft_text())
        {
            return;
        }
        self.accept_primary_candidate(PrimaryTurnCandidate::Draft(review), cx);
    }
    fn review_primary_queue(&mut self, expected_attempt: u64, request: QueueRequest, cx: &mut Context<Self>) {
        if self.local_cli.attempt != expected_attempt || !self.active_message_editor() { return; }
        let cli = &mut self.local_cli;
        if cli.live.steering.reviewing_prompt() { return; }
        if let QueueRequest::Change(ref snapshot, _) = request {
            if cli.live.primary.queue_choices.as_ref().is_none_or(|(q,_)|!q.same_review(snapshot))
                || cli.live.primary.queue_root.as_ref()!=cli.live.owners.as_ref().and_then(|o|o.owned_turn.as_ref()) { return; }
        }
        if cli.running || cli.live.primary.uncertain || cli.live.primary.editor.is_some()
            || cli.live.primary.queue_composer.is_some() || self.navigation.writing || self.closing { return; }
        let Some(owner) = cli.live.owners.clone() else { return; };
        let attempt = cli.attempt;
        cli.running = true;
        cli.live.primary.queue_review = None;
        let root = owner.owned_turn.clone();
        let moving = matches!(request, QueueRequest::Change(_, _));
        cli.live.primary.queue_menu = None;
        if !moving { cli.live.primary.queue_choices = None; }
        let deadline = Instant::now() + Duration::from_secs(12);
        let job = cx.background_executor().spawn(async move {
            let mut saved = owner.saved_until(deadline)?;
            match request {
                QueueRequest::List => match owner.owned_turn.as_deref() {
                    Some(turn) => saved.live_prompt_queue(&owner.peer, turn, deadline),
                    None => saved.primary_queue_choices(&owner.peer, deadline),
                }.map(QueueResponse::Choices),
                QueueRequest::Change(snapshot, action) => match owner.owned_turn.as_deref() {
                    Some(turn) => saved.change_live_prompt_queue(&owner.peer, turn, &snapshot, action, deadline),
                    None => saved.change_connected_queue(&owner.peer, &snapshot, action, deadline),
                }.map(QueueResponse::Choices),
                QueueRequest::First => saved.review_primary_queue_turn(&owner.peer, deadline).map(QueueResponse::Review),
                QueueRequest::Select(position, id, revision) => saved.review_selected_queue_turn(
                    &owner.peer, position, &id, revision, deadline,
                ).map(QueueResponse::Review),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running = false;
                if result.is_err() { cli.live.primary.queue_choices = None; }
                match result {
                    Ok(QueueResponse::Review(review)) => {
                        cli.live.primary.queue_review_token = Arc::new(());
                        cli.live.primary.queue_review = Some(review);
                        cli.notice = "Review the queued message and model before sending.".into();
                    }
                    Ok(QueueResponse::Choices(queue)) => {
                        cli.notice = if queue.0.rows.is_empty() {
                            "There are no queued prompts."
                        } else if root.is_some() {
                            "Drag to reorder or choose Steer to update this turn."
                        } else {
                            "Choose one queued message to review. The queue stays paused."
                        }.into();
                        cli.live.primary.queue_root = root;
                        cli.live.primary.queue_choices = Some(queue);
                    }
                    Err(ColdComposerError::Unknown) => cli.notice = "The change could not be confirmed. Read the queue again before retrying.".into(),
                    Err(_) => cli.notice = "The held queue or its saved context changed or is unavailable. Choose a queued chat again.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn queue_primary_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.active_message_editor() { return; }
        let cli = &mut self.local_cli;
        if cli.running || cli.live.primary.uncertain || cli.live.primary.composing(w, cx) || self.navigation.writing || self.closing { return; }
        let Some(editor) = &cli.live.primary.editor else { return; };
        let text = editor.input.read(cx).value().to_string();
        if editor.saved.submission_text_for(&text).is_none() || text != editor.saved.text() { return; }
        let input_id = editor.input.entity_id();
        let submitted = editor.input.read(cx).value();
        let Some(owner) = cli.live.owners.clone() else { return; };
        let attempt = cli.attempt;
        cli.running = true;
        cli.live.primary.review = None;
        let deadline = Instant::now() + Duration::from_secs(12);
        let job = cx.background_executor().spawn(async move {
            let mut saved = owner.saved_until(deadline)?;
            let review = saved.review_primary_queue_add(&owner.peer, deadline)?;
            if review.text() != text { return Err(ColdComposerError::Stale); }
            saved.enqueue_primary_draft(&owner.peer, review, deadline)?;
            // A transfer consumes the draft and all of its references. Only
            // a fresh draft can own any typing that arrived during the write.
            Ok::<_, ColdComposerError>(saved.review_primary_draft(&owner.peer, deadline).ok())
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let history = this.keyboard.history.clone();
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running = false;
                let ui = &mut cli.live.primary;
                let Some(editor) = ui.editor.as_mut().filter(|e| e.input.entity_id() == input_id) else {
                    cx.notify();
                    return;
                };
                match result {
                    Ok(next) => {
                        ui.removal = None;
                        if editor.input.read(cx).value() != submitted || editor.keys.composing(&editor.input, w, cx) {
                            editor.files = None;
                            if let Some(next) = next.filter(|draft| draft.text().is_empty() && !draft.has_references()) {
                                editor.saved = Arc::new(next);
                                cli.notice = "The saved follow-up was queued. Your later edits are still in the editor.".into();
                            } else {
                                ui.uncertain = true;
                                cli.notice = "The saved follow-up was queued. Copy your later edits before reopening the chat.".into();
                            }
                        } else {
                            if editor.input.read(cx).focus_handle(cx).is_focused(w) && w.is_visible() && w.is_window_active() {
                                history.focus(w, cx);
                            }
                            ui.editor = None;
                            cli.notice = "Saved follow-up added to the held queue.".into();
                        }
                    }
                    Err(e) => {
                        ui.uncertain = matches!(e, ColdComposerError::Unknown);
                        cli.notice = "The queue or saved draft changed, or the change could not be confirmed. Review the chat again.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn start_primary_queue(&mut self, attempt: u64, token: &Arc<()>, cx: &mut Context<Self>) {
        if self.local_cli.attempt != attempt || !self.active_message_editor()
            || !Arc::ptr_eq(token, &self.local_cli.live.primary.queue_review_token)
            || self.local_cli.live.owners.as_ref().is_none_or(|o| o.peer.restored_queue_held())
            || self.local_cli.running || self.local_cli.live.primary.uncertain || self.local_cli.live.primary.editor.is_some()
            || self.local_cli.live.primary.queue_composer.is_some()
            || self.navigation.writing || self.closing { return; }
        let Some(review) = self.local_cli.live.primary.queue_review.take() else { return; };
        self.accept_primary_candidate(PrimaryTurnCandidate::Queue(review), cx);
    }
    fn accept_primary_candidate(&mut self, candidate: PrimaryTurnCandidate, cx: &mut Context<Self>) {
        let cli = &mut self.local_cli;
        if cli.running || cli.live.primary.uncertain || self.navigation.writing || self.closing { return; }
        let Some(owner) = cli.live.owners.clone() else { return; };
        let queued = matches!(&candidate, PrimaryTurnCandidate::Queue(_));
        let sent_editor = match &candidate {
            PrimaryTurnCandidate::Draft(review) => cli.live.primary.editor.as_ref()
                .map(|editor| (editor.input.entity_id(), review.draft_text().to_owned())),
            _ => None,
        };
        let mobile = match &candidate {
            PrimaryTurnCandidate::Mobile(_, receipt) => Some(receipt.clone()),
            _ => None,
        };
        let attempt = cli.attempt;
        cli.running = true;
        let worker = owner.clone();
        let deadline = Instant::now() + Duration::from_secs(15);
        let prepare = cx.background_executor().spawn(async move {
            let mut saved = worker.saved_until(deadline)?;
            match candidate {
                PrimaryTurnCandidate::Draft(review) => saved.begin_primary_turn(&worker.peer, review, deadline),
                PrimaryTurnCandidate::Queue(review) => saved.begin_primary_queue_turn(&worker.peer, review, deadline),
                PrimaryTurnCandidate::Mobile(text, receipt) => saved.begin_mobile_turn(
                    &worker.peer, &text, receipt, deadline,
                ),
            }
        });
        cx.spawn(async move |this,cx|{
            let prepared=prepare.await;
            // A durable turn may exist even if the desktop view or connection
            // vanished during preparation. Never encourage a duplicate send.
            let detached = mobile.clone();
            let may_be_saved = matches!(&prepared, Ok(_) | Err(ColdComposerError::Unknown));
            let settled = this.update(cx,|this,cx|{
                let Some(cli)=this.connection_runtime_mut(attempt) else {
                    if let Some(receipt) = &mobile {
                        if may_be_saved { receipt.unknown(); }
                        else { receipt.failed("The selected chat changed before sending."); }
                    }
                    return;
                };
                let pending=match prepared{
                    Ok(p)=>Arc::new(p),
                    Err(e) => {
                        cli.running = false;
                        cli.live.primary.uncertain = matches!(e, ColdComposerError::Unknown);
                        if let Some(receipt) = &mobile {
                            if cli.live.primary.uncertain { receipt.unknown(); }
                            else { receipt.failed("The selected chat or its permissions changed. Review it on your desktop."); }
                        }
                        cli.notice = "The follow-up changed or its saved dispatch could not be confirmed. Reopen the chat to review it.".into();
                        cx.notify();
                        return;
                    }
                };
                cli.live.primary.completed_watch=None;
                cli.live.primary.pending=Some(pending.clone());
                cli.live.primary.streaming.clear();
                this.bind_spoken_command(attempt,pending.command_id());
                let deadline = Instant::now() + Duration::from_secs(15);
                let dispatch=cx.background_executor().spawn(async move{
                    // The pending turn is already durable. A timeout here requires
                    // reconciliation even if the dispatch itself never started.
                    let mut session = owner.saved_until(deadline)
                        .map_err(|_| ColdComposerError::Unknown)?;
                    let status=session.dispatch_primary_turn(&owner.peer,&pending,deadline)?;
                    Ok::<_,ColdComposerError>((status,session.owned_active_turn_id().map(str::to_owned),session.needs_recovery()))
                });
                cx.spawn(async move |this,cx|{
                    let result=dispatch.await;
                    if let Some(receipt) = &mobile {
                        match &result {
                            Ok((InteractiveReadStatus::Accepted, _, _)) => receipt.completed(),
                            Ok((InteractiveReadStatus::Rejected, _, _)) => receipt.failed("Muse did not receive the message."),
                            _ => receipt.unknown(),
                        }
                    }
                    let _=this.update(cx,|this,cx|{
                        let Some(cli)=this.connection_runtime_mut(attempt) else{return;};
                        cli.running=false;
                        match result{
                            Ok((status,turn,recovery))=>{
                                if let Some(o)=&mut cli.live.owners{o.owned_turn=turn;o.needs_recovery=recovery;}
                                cli.live.history_dirty=true;
                                let retire = sent_editor.as_ref().is_some_and(|(id, submitted)|
                                    cli.live.primary.editor.as_ref().is_some_and(|editor|
                                        retire_sent_followup(editor.input.entity_id() == *id,
                                            editor.input.read(cx).value().as_ref() == submitted.as_str(),
                                            editor.keys.pending() || crate::ordinary_startup_view::native_composition(),
                                            status == InteractiveReadStatus::Unconfirmed)));
                                if retire { cli.live.primary.editor=None; }
                                let retained = sent_editor.is_some() && cli.live.primary.editor.is_some();
                                cli.live.primary.review=None;
                                cli.notice=match status{
                                    InteractiveReadStatus::Accepted=>"Muse accepted the follow-up.",
                                    InteractiveReadStatus::Rejected if mobile.is_some() => "Muse did not receive the phone message.",
                                    InteractiveReadStatus::Rejected=>if queued {"Muse did not receive the request. The queued message remains available."} else {"Muse did not receive the follow-up. Your saved draft is available."},
                                    InteractiveReadStatus::Unconfirmed=>"Receipt could not be confirmed. Review the saved outcome before reconnecting."
                                }.into();
                                if retained { cli.notice.push_str(" Your held text remains available to copy; review the saved outcome before retrying."); }
                                if status!=InteractiveReadStatus::Accepted{
                                    cli.live.primary.uncertain=status==InteractiveReadStatus::Unconfirmed;
                                    cli.live.primary.pending=None;
                                    cli.live.primary.updates.clear();
                                }
                            }
                            Err(_) => {
                                cli.live.primary.uncertain = true;
                                if let Some(owner) = &mut cli.live.owners { owner.needs_recovery = true; }
                                cli.notice = "Muse follow-up delivery needs reconciliation. Reopen the saved session before trying again.".into();
                            }
                        }
                        cx.notify();
                    });
                }).detach();
                cx.notify();
            });
            if settled.is_err() {
                if let Some(receipt) = detached {
                    if may_be_saved { receipt.unknown(); }
                    else { receipt.failed("The selected chat closed before sending."); }
                }
            }
        }).detach();
        cx.notify();
    }
    pub(super) fn reconcile_primary(&mut self, attempt: u64, cx: &mut Context<Self>) -> bool {
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return false;
        };
        let Some(p) = cli.live.primary.pending.clone() else {
            return false;
        };
        let Some(owner) = cli.live.owners.clone() else {
            return false;
        };
        let queue=&cli.live.primary.updates;
        if cli.live.stopped.is_none() && queue.len()==1 && queue.front().is_some_and(|e|e.status()=="running")
            && cli.live.primary.next_stream_save.is_some_and(|until|Instant::now()<until){return false;}
        let event = cli.live.primary.updates.pop_front();
        if event.as_ref().is_some_and(|e|e.status()=="running"){
            cli.live.primary.next_stream_save=Some(Instant::now()+Duration::from_millis(350));
        }
        if event.is_none() && cli.live.stopped.is_none() {
            return false;
        }
        let terminal = event
            .as_ref()
            .is_none_or(|e| !matches!(e.status(), "running" | "accepted"));
        let watch=event.as_ref().is_some_and(|e|e.status()=="completed" && e.may_report_late());
        let note = event.as_ref().and_then(|e| e.finish_notice);
        let status = event.as_ref().map_or("unknown", |e| e.status());
        let changed_tools=event.as_ref().and_then(|e|Some((Selection{project_id:p.project_id().into(),task_id:Some(p.task_id().into())},e.turn_id()?.to_owned(),e.tool_activity_version())));
        cli.running = true;
        let until = Instant::now() + Duration::from_secs(10);
        let pending_owner = p.clone();
        let saved_owner = owner.saved.clone();
        let job = cx.background_executor().spawn(async move {
            let mut s = match owner.saved_until(until) {
                Ok(s) => s,
                Err(ColdComposerError::Stale) => return (event, None),
                Err(error) => return (event, Some(Err(error))),
            };
            // Once the operation starts, never retry it through the lock-wait path.
            let result = (|| {
                if let Some(e) = event.as_ref() {
                    s.apply_primary_update(&owner.peer, &p, e, until)?;
                } else {
                    s.close_unconfirmed_primary(&owner.peer, &p, until)?;
                }
                Ok::<_, ColdComposerError>((
                    s.owned_active_turn_id().map(str::to_owned),
                    s.needs_recovery(),
                ))
            })();
            (event, Some(result))
        });
        cx.spawn(async move|this,cx|{
            let (event, result)=job.await;
            let _=this.update(cx,|this,cx|{
                let Some(cli)=this.connection_runtime_mut(attempt) else{return;};
                cli.running=false;
                let Some(result) = result else {
                    // No write began. Restore only to the original pending session.
                    if cli.live.primary.pending.as_ref().is_some_and(|p| Arc::ptr_eq(p, &pending_owner))
                        && cli.live.owners.as_ref().is_some_and(|o| Arc::ptr_eq(&o.saved, &saved_owner))
                    {
                        if let Some(event) = event { cli.live.primary.updates.push_front(event); }
                    }
                    cx.notify();
                    return;
                };
                let committed=result.is_ok();
                if let Some(update) = event.as_ref().filter(|_| committed) {
                    if let Some(root) = update.turn_id() {
                        cli.live.dispatch.update(root, update.tool_activity_version(), update.activity_clipped(), update.visible_commands());
                    }
                }
                match result{
                    Ok((turn,recovery))=>{
                        if let Some(o)=&mut cli.live.owners{o.owned_turn=turn;o.needs_recovery=recovery;}
                        if terminal{cli.notice=format!("Saved follow-up outcome: {status}."); if let Some(text)=note {cli.notice.push(' ');cli.notice.push_str(text);}}
                        cli.live.primary.uncertain=recovery;
                    }
                    Err(_) => {
                        cli.live.primary.uncertain = true;
                        if let Some(owner) = &mut cli.live.owners { owner.needs_recovery = true; }
                        cli.notice = "The saved follow-up outcome could not be confirmed. Reconnect to review it.".into();
                    }
                }
                if terminal || cli.live.primary.uncertain{
                    let ui=&mut cli.live.primary;
                    if watch && !ui.uncertain {
                        if !ui.updates.iter().any(|e|e.follows_completed_turn()){
                            ui.completed_watch=ui.pending.take();
                        }
                    }else{
                        ui.completed_watch=None;ui.pending=None;ui.updates.clear();
                    }
                    ui.streaming.clear();cli.live.history_dirty=true;
                }
                if committed && terminal && status=="completed" {
                    if let Some(update)=event.as_ref(){this.finish_spoken_command(attempt,update.command_id(),update.assistant_text());}
                }
                if committed {if let Some((selected,root,version))=changed_tools{this.saved_tools_changed(&selected,&root,version,cx);}}
                cx.notify();
            });
        }).detach();
        true
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn spoken_connection(&self)->Option<u64>{
        let cli=&self.local_cli;
        let owner=cli.live.owners.as_ref()?;
        (!owner.needs_recovery && !cli.live.primary.uncertain && self.cli_target().is_some_and(|t|
            t.project_id==owner.peer.opened().project && t.task_id.as_ref()==Some(&owner.peer.opened().task)
        )).then_some(cli.attempt)
    }
    pub(in crate::ordinary_startup_view) fn spoken_editor_state(&self)->(bool,bool,bool){
        let cli=&self.local_cli;
        (cli.running,cli.live.primary.pending.is_some(),cli.live.primary.editor.is_some())
    }
    pub(in crate::ordinary_startup_view) fn spoken_draft_notice(&mut self){
        self.local_cli.notice="Clear the draft and attachments before talking to this agent.".into();
    }
    pub(in crate::ordinary_startup_view) fn agent_editor_empty(&self,w:&mut Window,cx:&mut Context<Self>)->bool{
        self.connected_voice_target().is_some() && self.local_cli.live.owners.as_ref().is_some_and(|o|!o.peer.restored_queue_held())
          && self.local_cli.live.primary.editor.as_ref().is_some_and(|e|e.input.read(cx).value().is_empty()&&
            !e.saved.has_references()&&e.saved.text().is_empty()&&!e.keys.composing(&e.input,w,cx))
    }
    pub(in crate::ordinary_startup_view) fn spoken_review_matches(&self,text:&str,w:&mut Window,cx:&mut Context<Self>)->bool{
        self.connected_voice_target().is_some() && !self.local_cli.live.primary.composing(w,cx)
            && self.local_cli.live.owners.as_ref().is_some_and(|o|!o.peer.restored_queue_held())
            && self.local_cli.live.primary.review.as_ref().is_some_and(|r|r.text()==text && r.draft_text()==text)
            && self.local_cli.live.primary.editor.as_ref().is_some_and(|e|e.input.read(cx).value().as_ref()==text && !e.saved.has_references())
    }
    pub(in crate::ordinary_startup_view) fn prepare_spoken_request(&mut self,text:String,w:&mut Window,cx:&mut Context<Self>){
        let Some(e)=self.local_cli.live.primary.editor.as_ref() else{return};
        e.input.update(cx,|i,cx|i.set_value(text,w,cx));
        self.prepare_primary_draft(true,w,cx);
    }
    pub(in crate::ordinary_startup_view) fn send_spoken_review(&mut self,w:&mut Window,cx:&mut Context<Self>){self.start_primary(w,cx);}
    pub(in crate::ordinary_startup_view) fn reopen_spoken_editor(&mut self,w:&mut Window,cx:&mut Context<Self>){self.edit_primary_draft(w,cx);}
}
