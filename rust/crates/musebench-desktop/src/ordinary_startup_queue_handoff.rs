use super::*;

const PAGE_SIZE: usize = 12;

// Keep a title or filename from visually crossing into another audience or
// file label. The actual queued text remains the verified source projection.
fn handoff_label(value: &str) -> String {
    let mut label = String::new();
    for ch in value.chars() {
        if ch.is_control() || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}') {
            label.extend(ch.escape_default());
        } else {
            label.push(ch);
        }
    }
    label
}

#[cfg(test)]
#[core::prelude::v1::test]
fn handoff_labels_keep_each_path_on_its_own_line() {
    assert_eq!(handoff_label("a\nb\u{202e}月"), r"a\nb\u{202e}月");
}


#[derive(Default)]
pub(super) struct HandoffUi {
    page: usize,
    provenance_page: Option<usize>,
    review: Option<SavedQueue>,
    submitted: Option<String>,
    confirmed: bool,
}
impl HandoffUi {
    pub(super) fn editing(&self) -> bool { self.review.is_some() }
    pub(super) fn changed(&self, text: &str) -> bool {
        // A receipt check is the only way to reconcile this submission
        // without opening the other chat. Keep it through generic navigation.
        if let Some(submitted) = &self.submitted {
            return !self.confirmed || submitted != text;
        }
        self.review.as_ref().and_then(SavedQueue::handoff_details)
            .is_some_and(|(_, _, _, _, _, original)| original != text)
    }
}

impl OrdinaryStartupView {
    fn handoff_available(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy() || self.closing || self.organizing() || self.section != Section::Code
            || self.plan.open() || self.project_preview.active() || self.gallery.open()
            || self.session_browser_open() || self.document_viewer.is_some()
            || !self.prompt_queue.visible || self.prompt_queue.edit.is_some()
            || self.selected.is_none() || self.saved.sidebar.active != self.selected
            || self.prompt_queue.composing(w, cx) { return false; }
        true
    }

    pub(super) fn open_queue_handoff(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.handoff_available(w, cx) || self.prompt_queue.unknown || self.prompt_queue.handoff.is_some() {
            return;
        }
        if self.composer.needs_review(w, cx) {
            self.status = "Save or discard the current draft before sharing context.".into();
        } else {
            self.app_control.suspend_document_frame();
            self.prompt_queue.handoff = Some(HandoffUi::default());
            self.prompt_queue.notice = "Choose a Muse chat to review its queue.".into();
        }
        cx.notify();
    }

    fn choose_handoff_recipient(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.handoff_available(w, cx) || self.prompt_queue.unknown
            || self.prompt_queue.handoff.as_ref().is_none_or(HandoffUi::editing) { return; }
        if self.composer.needs_review(w, cx) {
            self.status = "Save or discard your draft changes and refresh the queue.".into();
            cx.notify();
            return;
        }
        let Some(queue) = self.prompt_queue.review.clone() else { return; };
        let selected = self.selected.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        self.loading = true;
        self.prompt_queue.notice = "Checking both chats and the selected text files…".into();
        let read = cx.background_executor().spawn(async move {
            queue.review_handoff(profile, index, Instant::now() + Duration::from_secs(5))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.loading = false;
                cx.notify();
                if this.selected != selected || this.saved.sidebar.active != selected
                    || !Arc::ptr_eq(&expected_profile, &this.saved.profile) { return; }
                let Some(handoff) = &mut this.prompt_queue.handoff else { return; };
                match result {
                    Ok(review) => {
                        let Some((_, _, _, _, _, original)) = review.handoff_details() else { return; };
                        this.app_control.suspend_document_frame();
                        this.prompt_queue.input.update(cx, |input, cx| {
                            input.set_value(original.to_owned(), w, cx);
                            let end = input.value().len();
                            input.set_selected_range(end..end, cx);
                        });
                        handoff.review = Some(review);
                        this.prompt_queue.notice = "Review the recipient and the exact context below.".into();
                    }
                    Err(ColdComposerError::Stale) => this.prompt_queue.notice =
                        "A chat, draft or file has changed. Close this panel and refresh the saved queue.".into(),
                    Err(_) => this.prompt_queue.notice =
                        "Choose an idle Muse chat with queuing enabled and an available slot. Check that the selected files are readable.".into(),
                }
            });
        }).detach();
        cx.notify();
    }

    fn confirm_queue_handoff(
        &mut self, request: &str, displayed: &str, checking: bool,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.handoff_available(w, cx) { return; }
        let Some(handoff) = &self.prompt_queue.handoff else { return; };
        let Some(review) = handoff.review.clone() else { return; };
        let Some((_, _, title, project, _, _)) = review.handoff_details() else { return; };
        let recipient = format!("{} in {}", handoff_label(title), handoff_label(project));
        let check_only = handoff.submitted.is_some();
        if handoff.confirmed || !check_only && self.prompt_queue.unknown
            || checking != check_only || review.handoff_review_id() != Some(request) { return; }
        if !check_only && self.composer.needs_review(w, cx) {
            self.status = "Your source draft changed. Save it and reopen the handoff.".into();
            cx.notify();
            return;
        }
        let text = handoff.submitted.clone().unwrap_or_else(|| self.prompt_queue.input.read(cx).value().to_string());
        if text != displayed || review.handoff_preview(&text).is_none() {
            self.prompt_queue.notice = "The context changed. Review the updated preview before queueing.".into();
            cx.notify();
            return;
        }
        let submitted = text.clone();
        let Some(selected) = self.selected.clone() else { return; };
        let Some(task) = selected.task_id.clone() else { return; };
        let project = selected.project_id.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        self.loading = true;
        self.prompt_queue.writing = !check_only;
        self.prompt_queue.notice = if check_only { "Checking the saved receipt…" } else { "Saving the paused handoff…" }.into();
        let write = cx.background_executor().spawn(async move {
            let deadline = || Instant::now() + Duration::from_secs(5);
            // An uncertain result may be checked repeatedly but never resubmitted.
            if check_only {
                if !review.handoff_confirmed(profile.clone(), &text, deadline()).unwrap_or(false) {
                    return Err(ColdComposerError::Unknown);
                }
            } else {
                OrdinarySavedNavigation::change_queue(profile.clone(), review, Change::Handoff { text }, deadline())?;
            }
            let refreshed = OrdinarySavedNavigation::review_queue(profile.clone(), &project, &task, deadline()).ok();
            let composer = OrdinarySavedComposer::open(profile, &project, &task, deadline()).ok();
            Ok((refreshed, composer))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = write.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.loading = false;
                this.prompt_queue.writing = false;
                cx.notify();
                if this.selected.as_ref() != Some(&selected) || this.saved.sidebar.active.as_ref() != Some(&selected)
                    || !Arc::ptr_eq(&expected_profile, &this.saved.profile) || this.prompt_queue.handoff.is_none() { return; }
                match result {
                    Ok((queue, composer)) => {
                        this.refresh_queue_draft(composer, false, w, cx);
                        this.prompt_queue.unknown = queue.is_none();
                        this.prompt_queue.replace_review(queue, cx);
                        let interrupted = this.prompt_queue.composing(w, cx)
                            || this.prompt_queue.input.read(cx).value().as_ref() != submitted.as_str();
                        let mut notice = format!("Context queued and paused in {recipient}. Your source draft is unchanged.");
                        if interrupted {
                            notice.push_str(" Copy your latest edits before closing.");
                            if let Some(h) = &mut this.prompt_queue.handoff {
                                h.submitted = Some(submitted);
                                h.confirmed = true;
                            }
                        } else {
                            this.prompt_queue.handoff = None;
                        }
                        if this.prompt_queue.unknown { notice.push_str(" Refresh the saved queue before making other changes."); }
                        this.prompt_queue.notice = notice;
                    }
                    Err(ColdComposerError::Unknown) => {
                        if let Some(h) = &mut this.prompt_queue.handoff { h.submitted = Some(submitted); }
                        this.prompt_queue.unknown = true;
                        this.prompt_queue.notice = format!("Could not verify the save in {recipient}. Check the receipt or inspect that queue before creating another handoff.");
                    }
                    Err(ColdComposerError::Stale) => {
                        this.prompt_queue.unknown = true;
                        this.prompt_queue.notice = "A chat, draft or file changed. Copy your edits, close this panel and refresh the queue.".into();
                    }
                    Err(ColdComposerError::Unsupported) => this.prompt_queue.notice =
                        "Could not queue this handoff. Check the recipient’s queue and your selected files.".into(),
                }
            });
        }).detach();
        cx.notify();
    }

    fn handoff_provenance_panel(&self, mut panel: Div, ui: &HandoffUi, review: &SavedQueue,
        disabled: bool, cx: &mut Context<Self>) -> Div {
        let Some(count) = review.handoff_provenance_count() else { return panel; };
        let Some(request) = review.handoff_review_id() else { return panel; };
        if count == 0 {
            return panel.child("No messages in the reviewed source snapshot.");
        }
        let current_page = ui.provenance_page;
        let token = request.to_owned();
        let toggle = if current_page.is_some() { None } else { Some(0) };
        panel = panel.child(Button::new("ordinary.saved.queue.handoff.provenance.toggle")
            .label(if current_page.is_some() { "Hide source message provenance" } else { "Show source message provenance" })
            .on_activate(disabled || self.prompt_queue.unknown, cx.listener(move |v, _, w, cx| {
                v.change_handoff_provenance(&token, current_page, toggle, w, cx);
            })));
        let Some(page) = current_page else { return panel; };
        let first = page.saturating_mul(PAGE_SIZE).saturating_add(1);
        if first > count { return panel; }
        let last = first.saturating_add(PAGE_SIZE - 1).min(count);
        let mut group = div().id("ordinary.saved.queue.handoff.provenance").role(Role::Group)
            .aria_label("Original saved message selection and omissions").flex().flex_col().gap_1()
            .child(format!("Reviewed source snapshot messages {first}–{last} of {count}"))
            .child("Positions are local to the saved snapshot. Older messages may fall outside this snapshot. Open saved message checks the exact saved row and leaves your handoff review open. The original excerpt proposal is shown here; inspect the current editable preview for what will actually be queued.");
        let mut start = first;
        while start <= last {
            let Some((_, reason)) = review.handoff_provenance_row(start) else { break; };
            let mut end = start;
            while end < last && review.handoff_provenance_row(end + 1).is_some_and(|(_, next)| next == reason) {
                end += 1;
            }
            let range = if start == end { format!("Message {start}") } else { format!("Messages {start}–{end}") };
            let mut block = div().id(("ordinary.saved.queue.handoff.provenance.range", start))
                .role(Role::Group).aria_label(format!("{range} · {reason}"))
                .flex().flex_col().gap_1()
                .child(format!("{range} · {reason}"));
            for position in start..=end {
                let identity = review.handoff_provenance_row(position).and_then(|(id, _)| id)
                    .map(handoff_label).unwrap_or_else(|| "Identity unavailable".into());
                block = block.child(div().id(("ordinary.saved.queue.handoff.provenance.row", position))
                    .role(Role::Label).child(format!("{position} · {identity}")));
                if review.handoff_provenance_can_open(position) {
                    if let Some(id) = review.handoff_provenance_row(position).and_then(|(id, _)| id) {
                        let id = id.to_owned();
                        let token = request.to_owned();
                        block = block.child(Button::new(format!("ordinary.saved.queue.handoff.provenance.open.{position}"))
                            .label(format!("Open saved message {position}"))
                            .on_activate(disabled || self.prompt_queue.unknown || ui.submitted.is_some() || ui.confirmed,
                                cx.listener(move |v, _, w, cx| {
                                    v.open_handoff_provenance(&token, page, position, &id, w, cx);
                                })));
                    }
                }
            }
            group = group.child(block);
            start = end + 1;
        }
        panel = panel.child(group);
        let request = request.to_owned();
        for (id, label, destination) in [
            ("previous", "Previous source messages", page.checked_sub(1)),
            ("next", "More source messages", (last < count).then_some(page + 1)),
        ] {
            let token = request.clone();
            panel = panel.child(Button::new(format!("ordinary.saved.queue.handoff.provenance.{id}")).label(label)
                .on_activate(disabled || self.prompt_queue.unknown || destination.is_none(),
                    cx.listener(move |v, _, w, cx| {
                        if let Some(next) = destination {
                            v.change_handoff_provenance(&token, Some(page), Some(next), w, cx);
                        }
                    })));
        }
        panel
    }

    pub(in crate::ordinary_startup_view) fn handoff_history_navigation_current(
        &self, request: &str, page: usize, position: usize, id: &str,
    ) -> bool {
        if self.closing || self.section != Section::Code || self.has_full_view()
            || self.selected.is_none() || self.saved.sidebar.active != self.selected
            || !self.prompt_queue.visible || self.prompt_queue.unknown || self.prompt_queue.edit.is_some() {
            return false;
        }
        let Some(ui) = self.prompt_queue.handoff.as_ref().filter(|ui|
            !ui.confirmed && ui.submitted.is_none() && ui.provenance_page == Some(page)) else { return false; };
        let Some(review) = ui.review.as_ref().filter(|r| r.handoff_review_id() == Some(request)) else { return false; };
        review.handoff_provenance_can_open(position)
            && review.handoff_provenance_row(position).and_then(|(id, _)| id) == Some(id)
    }

    fn open_handoff_provenance(
        &mut self, request: &str, page: usize, position: usize, id: &str,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.handoff_available(w, cx) || self.prompt_queue.keys.pending()
            || !self.handoff_history_navigation_current(request, page, position, id) { return; }
        let Some(review) = self.prompt_queue.handoff.as_ref().and_then(|ui| ui.review.clone()) else { return; };
        self.open_handoff_history(review, request.to_owned(), page, position, id.to_owned(), w, cx);
    }

    fn change_handoff_provenance(&mut self, request: &str, expected: Option<usize>, next: Option<usize>,
        w: &mut Window, cx: &mut Context<Self>) {
        if !self.handoff_available(w, cx) || self.prompt_queue.unknown || self.prompt_queue.keys.pending() { return; }
        let Some(ui) = self.prompt_queue.handoff.as_mut().filter(|ui| !ui.confirmed && ui.submitted.is_none()
            && ui.provenance_page == expected) else { return; };
        let Some(review) = ui.review.as_ref().filter(|review| review.handoff_review_id() == Some(request)) else { return; };
        let Some(count) = review.handoff_provenance_count() else { return; };
        if next.is_some_and(|page| page.saturating_mul(PAGE_SIZE) >= count) { return; }
        ui.provenance_page = next;
        cx.notify();
    }

    pub(super) fn queue_handoff_panel(&self, ui: &HandoffUi, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_2();
        let disabled = busy || self.closing || ui.editing() && self.prompt_queue.keys.pending();
        if let Some(review) = &ui.review {
            let Some((source, project, target, destination, count, original)) = review.handoff_details() else { return panel; };
            let text = self.prompt_queue.input.read(cx).value().to_string();
            // An IME may have committed a different value while the
            // background write was settling. Show what was actually checked.
            let sent = ui.submitted.as_deref().unwrap_or(text.as_str());
            let preview = review.handoff_preview(sent);
            let Some((images, notes, source_only, target_only)) = review.handoff_draft_scope() else { return panel };
            let files = review.handoff_files().map(handoff_label).collect::<Vec<_>>();
            let length = text.encode_utf16().count();
            let Some(recipient_id) = review.handoff_recipient_id() else { return panel };
            let mut scope = div().id("ordinary.saved.queue.handoff.scope").role(Role::Group)
                .aria_label("Handoff audience and included files").flex().flex_col().gap_1()
                .child(format!("From {} · {}", handoff_label(source), handoff_label(project)))
                .child(format!("Recipient chat · {} · {} · {}",
                    handoff_label(target), handoff_label(destination), handoff_label(recipient_id)))
                .child(format!("Reviewed queue · {count} of 5 slots used"))
                .child("The handoff adds one entry and pauses the recipient’s queue. Both drafts and permissions stay unchanged. No prompt runs now.")
                .child(format!("Excluded from the source draft · {images} images · {notes} page notes"));
            if source_only {
                scope = scope.child("The source draft contains only attachments. Only the text files listed here travel with the context you enter.");
            }
            if target_only {
                scope = scope.child("The recipient already has an attachment-only draft. The queued entry stays separate.");
            }
            if files.is_empty() {
                scope = scope.child("No files included.");
            } else {
                scope = scope.child(format!("Included text files · {} · Paths, hashes and full snapshot text", files.len()))
                    .child(div().id("ordinary.saved.queue.handoff.files").max_h(px(96.)).overflow_y_scroll().child(files.join("\n")));
            }
            panel = panel.child(scope)
                .child(self.prompt_queue.keys.container().child(Textarea::new(&self.prompt_queue.input)
                    .accessibility_id("ordinary.saved.queue.handoff.text")
                    .aria_label("Context for the recipient").readonly(busy || self.prompt_queue.unknown || ui.confirmed).disabled(self.closing)))
                .child(format!("{length} / 8,000 characters · Edits here leave your draft unchanged."));
            if ui.submitted.is_none() && !ui.confirmed {
                if let Some((filtered, over_budget)) = review.handoff_omissions() {
                    panel = panel.child(format!("Saved snapshot · {filtered} ineligible messages · {over_budget} more exceed the original size limit. Only complete user and assistant text without attachments qualifies."));
                }
                if let Some((expanded, included, _, request)) = review.handoff_history() {
                    let removing = text == expanded;
                    let unchanged = text == original;
                    let request = request.to_owned();
                    let summary = if removing { format!("{included} conversation excerpts included.") }
                        else if unchanged { format!("No excerpts included. {included} messages fit.") }
                        else { "Edited context. Check the preview for any remaining excerpts.".to_owned() };
                    panel = panel
                        .child(summary)
                        .child(Button::new("ordinary.saved.queue.handoff.history")
                            .label(if removing { "Remove conversation excerpts" } else { "Add conversation excerpts" })
                            .on_activate(disabled || self.prompt_queue.unknown || !(removing || unchanged),
                                cx.listener(move |v, _, w, cx| {
                                    if !v.handoff_available(w, cx) || v.prompt_queue.unknown
                                        || v.prompt_queue.keys.pending() { return; }
                                    let Some(state) = v.prompt_queue.handoff.as_ref().filter(|s| !s.confirmed && s.submitted.is_none()) else { return; };
                                    let Some(queue) = &state.review else { return; };
                                    let Some((full, _, _, token)) = queue.handoff_history() else { return; };
                                    let Some((_, _, _, _, _, base)) = queue.handoff_details() else { return; };
                                    let (expected, next) = if removing { (full, base) } else { (base, full) };
                                    if token != request || v.prompt_queue.input.read(cx).value().as_ref() != expected { return; }
                                    let next = next.to_owned();
                                    v.prompt_queue.input.update(cx, |input, cx| {
                                        input.set_value(next, w, cx);
                                        let end = input.value().len();
                                        input.set_selected_range(end..end, cx);
                                    });
                                    cx.notify();
                                })));
                    if !(removing || unchanged) {
                        panel = panel.child("Custom edits are preserved. The excerpt toggle is unavailable while this text is edited.");
                    }
                } else {
                    panel = panel.child("No conversation excerpts available for this draft.");
                }
                panel = self.handoff_provenance_panel(panel, ui, review, disabled, cx);
                panel = panel.child("Older history outside this snapshot stays private. Review the full preview for sensitive details.");
            }
            if let Some(body) = &preview {
                let label = if ui.confirmed { "Confirmed queued text" }
                    else if ui.submitted.is_some() { "Submitted text awaiting verification" }
                    else { "Preview of queued text" };
                if sent != text.as_str() {
                    panel = panel.child("Your latest local text above differs from the submission below. Copy your changes before closing.");
                }
                panel = panel.child(format!("{label} · {} / 16,000 characters", body.encode_utf16().count()))
                    .child(div().id("ordinary.saved.queue.handoff.preview").max_h(px(170.)).overflow_y_scroll().child(body.clone()));
            } else {
                panel = panel.child(if length > 8000 {
                    "Shorten the text to 8,000 characters."
                } else if text.trim().is_empty() {
                    "Enter the context you want to share."
                } else {
                    "Shorten the context or select fewer text files in the source draft to fit 16,000 characters."
                });
            }
            if !ui.confirmed {
                let check_only = ui.submitted.is_some();
                let Some(request) = review.handoff_review_id().map(str::to_owned) else { return panel };
                let displayed = sent.to_owned();
                panel = panel.child(Button::new("ordinary.saved.queue.handoff.confirm")
                    .label(if check_only { "Check saved receipt" } else { "Queue context and pause recipient" })
                    .on_activate(disabled || !check_only && (self.prompt_queue.unknown || preview.is_none()),
                        cx.listener(move |this, _, w, cx| this.confirm_queue_handoff(&request, &displayed, check_only, w, cx))));
            }
        } else if let Some(queue) = &self.prompt_queue.review {
            let recipients = queue.handoff_recipients();
            let count = recipients.len();
            if count == 0 {
                panel = panel.child("Create or restore another Muse chat to receive context.");
            }
            let mut list = div().id("ordinary.saved.queue.handoff.recipients").flex().flex_col().gap_2()
                .max_h(px(230.)).overflow_y_scroll();
            for (index, (id, title, project)) in recipients.enumerate().skip(ui.page * PAGE_SIZE).take(PAGE_SIZE) {
                let suffix = id.chars().take(8).collect::<String>();
                let snapshot = self.prompt_queue.snapshot.clone();
                list = list.child(Button::new(("ordinary.saved.queue.handoff.recipient", index))
                    .label(format!("{} · {} · {suffix}", handoff_label(title), handoff_label(project)))
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                        if std::sync::Arc::ptr_eq(&snapshot, &this.prompt_queue.snapshot) {
                            this.choose_handoff_recipient(index, w, cx);
                        }
                    })));
            }
            panel = panel.child(list);
            if count > PAGE_SIZE {
                for (key, label, page) in [
                    ("previous", "Previous chats", ui.page.checked_sub(1)),
                    ("next", "More chats", ((ui.page + 1) * PAGE_SIZE < count).then_some(ui.page + 1)),
                ] {
                    panel = panel.child(Button::new(format!("ordinary.saved.queue.handoff.{key}")).label(label)
                        .on_activate(disabled || page.is_none(), cx.listener(move |this, _, _, cx| {
                            if let (Some(h), Some(page)) = (&mut this.prompt_queue.handoff, page) {
                                h.page = page;
                                cx.notify();
                            }
                        })));
                }
            }
        }
        panel.child(Button::new("ordinary.saved.queue.handoff.close")
            .label(if ui.submitted.is_some() && !ui.confirmed { "Discard local edits and close without verifying" }
                else if ui.changed(self.prompt_queue.input.read(cx).value().as_ref()) { "Discard local edits and close" }
                else { "Close handoff" })
            .on_activate(disabled, cx.listener(|this, _, w, cx| {
                if this.busy() || this.prompt_queue.composing(w, cx) { return; }
                this.prompt_queue.handoff = None;
                if this.prompt_queue.unknown {
                    this.prompt_queue.notice = "Check the recipient’s saved queue before creating another handoff. Refresh this queue to continue.".into();
                } else { this.prompt_queue.notice = String::new(); }
                this.keyboard.history.focus(w, cx);
                cx.notify();
            })))
    }
}
