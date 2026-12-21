use crate::ordinary_startup_view::composer::input::{edit_key, queue_key, queue_move, EditKey};

fn live_queue_control_current(same_editor: bool, same_attempt: bool, same_mode: bool,
    same_text: bool, composing: bool, locked: bool) -> bool {
    same_editor && same_attempt && same_mode && same_text && !composing && !locked
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn live_queue_stale_controls_cannot_change_newer_editor_state() {
    assert!(live_queue_control_current(true, true, true, true, false, false));
    assert!(!live_queue_control_current(false, true, true, true, false, false));
    assert!(!live_queue_control_current(true, false, true, true, false, false));
    assert!(!live_queue_control_current(true, true, false, true, false, false));
    assert!(!live_queue_control_current(true, true, true, false, false, false));
    assert!(!live_queue_control_current(true, true, true, true, true, false));
    assert!(!live_queue_control_current(true, true, true, true, false, true));
}

// Separate transient editor for the next message. A streaming update must not
// replace its contents, move focus, or turn it into an immediate send.
struct LiveQueueComposer {
    input: Entity<TextareaState>,
    keys: InputKeys,
    _change: Subscription,
    mode: &'static str,
    editing: Option<(SavedQueue, usize)>,
    writing: bool,
    uncertain: bool,
    added: bool,
}
impl LiveQueueComposer {
    fn dirty(&self, cx: &App) -> bool {
        let text = self.input.read(cx).value();
        match &self.editing {
            Some((snapshot, position)) => snapshot.rows.get(*position).is_none_or(|row| {
                row.mode != self.mode || text.as_ref() != row.text.as_str()
            }),
            None => !text.is_empty(),
        }
    }
    fn valid(&self, cx: &App) -> bool {
        let text = self.input.read(cx).value();
        self.dirty(cx)
            && !text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()).is_empty()
            && !text.contains('\0') && text.encode_utf16().take(16001).count() <= 16000
    }
}

impl OrdinaryStartupView {
    fn live_queue_key(
        &mut self, field: &Entity<TextareaState>, key: &Keystroke, w: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if !self.active_message_editor()
            || self.local_cli.live.primary.editor.is_some()
        { return false; }
        let Some(form) = self.local_cli.live.primary.queue_composer.as_ref()
            .filter(|form| &form.input == field) else { return false };
        if form.editing.is_some() {
            match edit_key(key) {
                Some(EditKey::Discard) => {
                    self.discard_live_queue(w, cx);
                    return true;
                }
                Some(EditKey::Save) => {}
                None => return false,
            }
        } else if !queue_key(key) && !submit_key(self, key) {
            return false;
        }
        self.save_live_queue(w, cx);
        true
    }

    fn discard_live_queue(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let ui = &mut self.local_cli.live.primary;
        if ui.queue_composer.as_ref().is_none_or(|f| f.writing) || ui.composing(w, cx) { return; }
        ui.queue_composer = None;
        self.keyboard.history.focus(w, cx);
        cx.notify();
    }

    fn open_live_queue(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.active_message_editor() || crate::ordinary_startup_view::native_composition() { return; }
        let cli = &mut self.local_cli;
        if cli.running || self.closing || self.navigation.writing || cli.live.primary.uncertain
            || cli.live.primary.editor.is_some() || cli.live.primary.queue_composer.is_some()
            || !cli.live.owners.as_ref().is_some_and(|o| o.owned_turn.is_some() && !o.needs_recovery) {
            return;
        }
        let input = cx.new(|cx| TextareaState::new(w, cx).auto_grow(2, 6)
            .placeholder("Write another prompt for this chat"));
        let change = cx.subscribe_in(&input, w, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        if w.is_visible() && w.is_window_active() { input.read(cx).focus_handle(cx).focus(w, cx); }
        let keys = InputKeys::new(&input, w, cx, Self::live_queue_key);
        cli.live.primary.queue_composer = Some(LiveQueueComposer {
            input, keys, _change: change, mode: "chat", editing: None, writing: false, uncertain: false, added: false,
        });
        cx.notify();
    }

    // A connected follow-up and queue editor are mutually exclusive. Keep
    // the follow-up in place until the fresh held queue has an editable tail.
    fn edit_last_connected_prompt(&mut self, field: &Entity<TextareaState>, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.active_message_editor() || crate::ordinary_startup_view::native_composition() { return false; }
        let cli = &mut self.local_cli;
        let ui = &cli.live.primary;
        let Some(editor) = ui.editor.as_ref().filter(|e| &e.input == field) else { return false };
        let Some(owner) = cli.live.owners.clone().filter(|o| o.owned_turn.is_none()) else { return false };
        if ui.queue_composer.is_some() || ui.pending.is_some() || ui.composing(w,cx) { return false; }
        if ui.dirty(cx) || editor.files.is_some() || ui.removal.is_some() || ui.review.is_some() {
            cli.notice = "Save the draft and finish any open review before switching to the queue.".into();
            cx.notify();
            return true;
        }
        let attempt = cli.attempt;
        let input = field.clone();
        let prior_focus = w.focused(cx);
        cli.running = true;
        cli.notice = "Reading the last paused prompt…".into();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            owner.saved_until(deadline).ok()?.primary_queue_choices(&owner.peer, deadline).ok()
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(cli) = this.connection_runtime_mut(attempt) else { return };
                cli.running = false;
                cli.notice = "Queue review stopped. Your follow-up draft is unchanged.".into();
                cx.notify();
                if this.local_cli.attempt != attempt || !this.active_message_editor()
                    || crate::ordinary_startup_view::native_composition()
                    || (w.focused(cx).is_some() && w.focused(cx) != prior_focus)
                    || this.local_cli.live.owners.as_ref().is_none_or(|o| o.owned_turn.is_some()) { return; }
                let cli = &mut this.local_cli;
                let ui = &mut cli.live.primary;
                if ui.dirty(cx) || ui.composing(w,cx) || ui.pending.is_some() || ui.queue_composer.is_some()
                    || ui.removal.is_some() || ui.review.is_some()
                    || ui.editor.as_ref().is_none_or(|e| e.input != input || e.files.is_some()) { return; }
                let Some((queue, _)) = result else {
                    cli.notice = "The paused queue is unavailable. Review it before editing.".into();
                    return;
                };
                if crate::ordinary_startup_view::prompt_queue::last_editable_prompt(queue.held, &queue.rows).is_none() {
                    cli.notice = if queue.rows.is_empty() { "There are no queued prompts." }
                        else { "The last prompt is locked. No earlier prompt was selected." }.into();
                    return;
                }
                let position = queue.rows.len() - 1;
                let editor = ui.editor.take();
                this.edit_connected_prompt(queue, position, w, cx);
                if this.local_cli.live.primary.queue_composer.is_none() {
                    this.local_cli.live.primary.editor = editor;
                } else {
                    this.local_cli.notice = "Editing the last paused prompt. Your saved follow-up is unchanged.".into();
                }
            });
        }).detach();
        cx.notify();
        true
    }

    fn edit_connected_prompt(&mut self, snapshot: SavedQueue, position: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.active_message_editor() || crate::ordinary_startup_view::native_composition() { return; }
        let cli = &mut self.local_cli;
        if cli.running || self.closing || self.navigation.writing || cli.live.primary.uncertain
            || cli.live.primary.editor.is_some() || cli.live.primary.queue_composer.is_some()
            || !cli.live.owners.as_ref().is_some_and(|o| !o.needs_recovery) {
            return;
        }
        let Some(row) = snapshot.rows.get(position).filter(|r| r.editable && snapshot.held) else { return; };
        let mode = if row.mode == "plan" { "plan" } else { "chat" };
        let input = cx.new(|cx| TextareaState::new(w, cx).auto_grow(3, 8));
        input.update(cx, |state, cx| {
            state.set_value(row.text.clone(), w, cx);
            let end = state.value().len();
            state.set_selected_range(end..end, cx);
        });
        let change = cx.subscribe_in(&input, w, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        if w.is_visible() && w.is_window_active() { input.read(cx).focus_handle(cx).focus(w, cx); }
        let keys = InputKeys::new(&input, w, cx, Self::live_queue_key);
        cli.live.primary.queue_composer = Some(LiveQueueComposer {
            input, keys, _change: change, mode, editing: Some((snapshot, position)), writing: false, uncertain: false, added: false,
        });
        cx.notify();
    }

    fn save_live_queue(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.active_message_editor() { return; }
        let cli = &mut self.local_cli;
        if cli.running || self.closing || self.navigation.writing || cli.live.primary.uncertain
            || cli.live.primary.composing(w, cx) {
            return;
        }
        let Some(owner) = cli.live.owners.clone().filter(|o| !o.needs_recovery) else { return; };
        let Some(form) = &mut cli.live.primary.queue_composer else { return; };
        if form.writing || form.uncertain || form.added || !form.valid(cx) { return; }
        let text = form.input.read(cx).value().to_string();
        let submitted = form.input.read(cx).value();
        let input_id = form.input.entity_id();
        let mode = form.mode;
        let editing = form.editing.clone();
        let attempt = cli.attempt;
        let root = owner.owned_turn.clone();
        form.writing = true;
        cli.running = true;
        cli.notice = "Saving the paused prompt…".into();
        let work = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut saved = owner.saved_until(deadline)?;
            if let Some((snapshot, position)) = editing {
                let row = snapshot.rows.get(position).ok_or(ColdComposerError::Stale)?;
                let change = SavedQueueChange::EditPrompt { item: row.id.clone(), text, mode: mode.into() };
                let updated = match owner.owned_turn.as_deref() {
                    Some(turn) => saved.change_live_prompt_queue(&owner.peer,turn,&snapshot,change,deadline),
                    None => saved.change_connected_queue(&owner.peer,&snapshot,change,deadline),
                }?;
                Ok((updated.0.rows.len(), Some(updated)))
            } else {
                let count = saved.queue_connected_text(&owner.peer, owner.owned_turn.as_deref(), &text, mode, deadline)?;
                // A refresh failure does not undo an acknowledged append.
                let view = owner.owned_turn.as_deref().and_then(|turn|
                    saved.live_prompt_queue(&owner.peer, turn, deadline).ok());
                Ok((count, view))
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let history = this.keyboard.history.clone();
                let Some(cli) = this.connection_runtime_mut(attempt) else { return; };
                cli.running = false;
                let ui = &mut cli.live.primary;
                let Some(current) = ui.queue_composer.as_ref().filter(|f| f.input.entity_id() == input_id) else { return };
                let changed = current.input.read(cx).value() != submitted || current.mode != mode
                    || current.keys.composing(&current.input, w, cx);
                let focused = current.input.read(cx).focus_handle(cx).is_focused(w);
                if let Some(form) = &mut ui.queue_composer {
                    form.writing = false;
                    form.uncertain = matches!(result, Err(ColdComposerError::Unknown));
                }
                cli.notice = match result {
                    Ok((count, queue)) => {
                        ui.queue_review = None;
                        ui.queue_root = root;
                        ui.queue_menu = None;
                        ui.queue_choices = queue;
                        if changed {
                            let Some(form) = &mut ui.queue_composer else { return };
                            // Continuing an edit requires the post-write revision of
                            // the same row. An append returns only a count, so never
                            // guess which prompt to replace or append it twice.
                            let updated = form.editing.as_ref().and_then(|(old, index)| {
                                let old = old.rows.get(*index)?;
                                let (next, _) = ui.queue_choices.as_ref()?;
                                let position = next.rows.iter().position(|row| row.id == old.id
                                    && row.revision == old.revision + 1 && row.editable
                                    && submitted.as_ref() == row.text.as_str() && row.mode == mode)?;
                                Some((next.clone(), position))
                            });
                            if let Some(updated) = updated {
                                form.editing = Some(updated);
                                "The earlier edit was saved. Review your latest changes before saving again.".into()
                            } else {
                                form.added = true;
                                "The earlier text was queued. Copy your later edits before reopening the queue.".into()
                            }
                        } else {
                            ui.queue_composer = None;
                            if focused && w.is_visible() && w.is_window_active() {
                                history.focus(w, cx);
                            }
                            format!("Saved in the paused queue · {count} of 5 prompts. Your saved draft is unchanged.")
                        }
                    }
                    Err(ColdComposerError::Stale) =>
                        "The chat, queue or current turn changed. Keep a copy of your text and reopen the queue.".into(),
                    Err(ColdComposerError::Unsupported) =>
                        "Check that queuing is enabled, fewer than five prompts are saved, and no reviewed context or goal is pending.".into(),
                    Err(ColdComposerError::Unknown) =>
                        "The queue write could not be confirmed. Review the saved queue before using this text again.".into(),
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn render_live_queue(&self, available: bool, cx: &mut Context<Self>) -> Div {
        let cli = &self.local_cli;
        let busy = cli.running || self.navigation.writing || self.closing;
        let mut panel = div().flex().flex_col().gap_2();
        let attempt = cli.attempt;
        let reviewing = cli.live.steering.reviewing_prompt();
        let current = cli.live.primary.queue_root.as_ref() == cli.live.owners.as_ref().and_then(|o| o.owned_turn.as_ref());
        if current {
            panel = panel.child(self.prompt_strip(busy || reviewing || cli.live.primary.queue_composer.is_some(), cx));
        }
        let Some(form) = &cli.live.primary.queue_composer else {
            let mut actions = div().flex().items_center().gap_2()
                .child(Button::new("ordinary.primary.queue.compose").label("Queue a prompt")
                    .on_activate(busy || !available || reviewing, cx.listener(|v, _, w, cx| v.open_live_queue(w, cx))));
            if !current || cli.live.primary.queue_choices.is_none() {
                actions = actions.child(Button::new("ordinary.primary.queue.active.list").label("View queue")
                    .on_activate(busy || reviewing, cx.listener(move|v,_,_,cx|v.review_primary_queue(attempt, QueueRequest::List,cx))));
            }
            return panel.child(actions);
        };
        let locked = form.uncertain || form.added || form.writing || form.keys.pending() || !available;
        let length = form.input.read(cx).value().encode_utf16().count();
        let mut controls = div().flex().flex_wrap().gap_2();
        let rendered_id = form.input.entity_id();
        let rendered_mode = form.mode;
        let rendered_text = form.input.read(cx).value().to_string();
        let rendered_attempt = cli.attempt;
        for (mode, name) in [("chat", "Chat"), ("plan", "Plan")] {
            let selected = form.mode == mode;
            let expected_text = rendered_text.clone();
            controls = controls.child(Button::new(format!("ordinary.primary.queue.mode.{mode}"))
                .label(if selected { format!("{name} (selected)") } else { name.to_owned() })
                .on_activate(locked || selected, cx.listener(move |v, _, w, cx| {
                    let composing = v.local_cli.live.primary.composing(w, cx);
                    let same_attempt = v.local_cli.attempt == rendered_attempt;
                    let busy = v.local_cli.running || v.navigation.writing || v.closing || v.local_cli.live.primary.uncertain;
                    if let Some(form) = v.local_cli.live.primary.queue_composer.as_mut() {
                        if !live_queue_control_current(form.input.entity_id() == rendered_id, same_attempt,
                            form.mode == rendered_mode, form.input.read(cx).value().as_ref() == expected_text,
                            composing, busy || form.writing || form.uncertain || form.added || form.keys.pending()) { return; }
                        form.mode = mode;
                        cx.notify();
                    }
                })));
        }
        if form.added {
            panel = panel.child("Earlier text queued. Copy these later changes before closing the editor.");
        } else if form.uncertain {
            panel = panel.child("Save unconfirmed. Check the queue before submitting this prompt again.");
        } else if !available {
            panel = panel.child("This session needs recovery. Keep a copy of your text before closing.");
        }
        let editing = form.editing.is_some();
        if let Some((snapshot, position)) = &form.editing {
            if let Some(row) = snapshot.rows.get(*position) {
                panel = panel.child(format!("Editing prompt {} · revision {} · {} files · {} screenshots · {} page annotations",
                    position + 1, row.revision, row.files, row.images, row.annotations))
                    .child("This connected editor changes text and mode only. Existing attachments remain with the queued prompt; manage attachments in the saved queue.");
            }
        } else {
            panel = panel.child("The next prompt stays paused. This adds text and mode only; your saved draft, files, screenshots and page annotations stay separate.");
        }
        let save_text = rendered_text.clone();
        let discard_text = rendered_text;
        panel.child(form.keys.container().child(Textarea::new(&form.input)
                .accessibility_id("ordinary.primary.queue.input")
                .aria_label(if editing { "Edit queued prompt" } else { "New prompt for the paused queue" })
                .readonly(form.writing || form.added || form.uncertain || !available)))
            .child(if editing { format!("{length} / 16,000 · Ctrl+Enter to save · Esc to discard") }
                else { format!("{length} / 16,000 · Alt+Enter to queue") })
            .child(controls.child(Button::new("ordinary.primary.queue.append")
                .label(if editing { "Save queue changes" } else { "Add to paused queue" })
                .on_activate(busy || locked || !form.valid(cx), cx.listener(move |v, _, w, cx| {
                    let composing = v.local_cli.live.primary.composing(w,cx);
                    let current = v.local_cli.live.primary.queue_composer.as_ref().is_some_and(|form|
                        live_queue_control_current(form.input.entity_id() == rendered_id, v.local_cli.attempt == rendered_attempt,
                            form.mode == rendered_mode, form.input.read(cx).value().as_ref() == save_text,
                            composing, form.writing || form.uncertain || form.added || form.keys.pending()));
                    if current { v.save_live_queue(w, cx); }
                })))
            .child(Button::new("ordinary.primary.queue.cancel")
                .label(if editing { "Discard queue changes" } else { "Discard queued prompt draft" })
                .on_activate(form.writing || form.keys.pending(),
                    cx.listener(move |v, _, w, cx| {
                        let composing = v.local_cli.live.primary.composing(w,cx);
                        let current = v.local_cli.live.primary.queue_composer.as_ref().is_some_and(|form|
                            live_queue_control_current(form.input.entity_id() == rendered_id, v.local_cli.attempt == rendered_attempt,
                                form.mode == rendered_mode, form.input.read(cx).value().as_ref() == discard_text,
                                composing, form.writing || form.keys.pending()));
                        if current { v.discard_live_queue(w, cx); }
                    }))))
    }
}
