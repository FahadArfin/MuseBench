use super::*;
use gpui_kit::component::button::Button;

#[derive(Default)]
pub(super) struct ReviewUi {
    owner: Option<(Target, String, u64)>,
    runs: Vec<String>,
    run: Option<OrdinaryCodeRunReview>,
    file: usize,
    part: usize,
    after: bool,
    note: Option<Entity<InputState>>,
    start: Option<Entity<InputState>>,
    end: Option<Entity<InputState>>,
    feedback: Option<String>,
    pending: Option<(Read, OrdinaryTicket)>,
    unknown: bool,
    message: String,
}
enum Read {
    Index,
    Run(String),
    Mark(OrdinaryCodeReviewMarkParams),
    Feedback,
}
impl ReviewUi {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
}

fn inline_file(run: &OrdinaryCodeRunReview, index: usize) -> Option<&OrdinaryCodeSourceFile> {
    match &run.files {
        OrdinaryCodeData::Inline(rows) => rows.get(index),
        _ => None,
    }
}
fn text_side(file: &OrdinaryCodeSourceFile, after: bool) -> Option<&str> {
    if file.binary == Some(true) || file.omitted == Some(true) {
        return None;
    }
    let (hash, text) = if after {
        (&file.after_hash, &file.after)
    } else {
        (&file.before_hash, &file.before)
    };
    match (hash, text) {
        (Some(_), Some(OrdinaryCodeData::Inline(text))) => Some(text),
        _ => None,
    }
}
impl OrdinaryCodeView {
    fn run_review_current(&self) -> bool {
        !self.stale
            && !self.closing
            && !self.actor_stopped
            && self
                .saved_run_review
                .owner
                .as_ref()
                .is_some_and(|(owner, selection, epoch)| {
                    *epoch == self.event_epoch
                        && self.snapshot.as_ref().is_some_and(|s| {
                            s.selection == *selection
                                && s.active.as_ref().is_some_and(|a| {
                                    a.project_id == owner.project_id && a.task_id == owner.task_id
                                })
                        })
                })
    }
    fn run_review_send(&mut self, kind: Read, operation: OrdinaryCodeOperation) {
        if self.pending.is_some()
            || self.saved_run_review.pending.is_some()
            || self.saved_run_review.unknown
        {
            return;
        }
        match self.actor.submit(operation) {
            Ok(ticket) => self.saved_run_review.pending = Some((kind, ticket)),
            Err(_) => {
                self.saved_run_review.message =
                    "The source could not admit this review request.".into()
            }
        }
    }
    fn load_run_review_index(&mut self) {
        if self.stale || self.dirty() || self.actor_stopped || self.saved_run_review.unknown {
            return;
        }
        let Some(owner) = self.active() else { return };
        let Some(task_id) = owner.task_id.clone() else {
            return;
        };
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        self.saved_run_review.owner = Some((owner, snapshot.selection.clone(), self.event_epoch));
        self.saved_run_review.runs.clear();
        self.saved_run_review.run = None;
        self.saved_run_review.feedback = None;
        self.run_review_send(
            Read::Index,
            OrdinaryCodeOperation::CodeReviewFile(OrdinaryCodeReviewFileParams {
                task_id,
                scope: OrdinaryCodeReviewFileParamsScope::V1,
                run_id: None,
            }),
        );
    }
    fn load_saved_run(&mut self, run_id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.run_review_current() {
            return;
        }
        let Some((owner, _, _)) = &self.saved_run_review.owner else {
            return;
        };
        let Some(task_id) = owner.task_id.clone() else {
            return;
        };
        if !self.saved_run_review.runs.contains(&run_id) {
            return;
        }
        if self.saved_run_review.note.is_none() {
            self.saved_run_review.note = Some(cx.new(|cx| InputState::new(window, cx)));
            self.saved_run_review.start = Some(cx.new(|cx| {
                let mut v = InputState::new(window, cx);
                v.set_value("1", window, cx);
                v
            }));
            self.saved_run_review.end = Some(cx.new(|cx| {
                let mut v = InputState::new(window, cx);
                v.set_value("1", window, cx);
                v
            }));
        }
        self.saved_run_review.run = None;
        self.saved_run_review.feedback = None;
        self.saved_run_review.file = 0;
        self.saved_run_review.part = 0;
        self.saved_run_review.after = true;
        self.run_review_send(
            Read::Run(run_id.clone()),
            OrdinaryCodeOperation::CodeReviewRun(OrdinaryCodeReviewRunParams { task_id, run_id }),
        );
    }
    pub(super) fn poll_saved_run_review(&mut self) -> bool {
        let Some((kind, ticket)) = self.saved_run_review.pending.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.saved_run_review.pending = Some((kind, ticket));
            return false;
        };
        let mutation = matches!(kind, Read::Mark(_));
        if let Read::Mark(sent) = &kind {
            match result
                .ok()
                .filter(|r| r.error.is_none())
                .and_then(|r| r.result)
            {
                Some(OrdinaryCodeResult::CodeReviewMark(receipt)) => {
                    match receipt.outcome {
                        OrdinaryCodeOutcome::Applied => {
                            self.saved_run_review.message=format!("{} confirmed for {}. Reload captures before another review action.",if sent.reviewed{"Reviewed mark"}else{"Unreviewed mark"},sent.path);
                            self.saved_run_review.run = None;
                            self.refresh();
                        }
                        OrdinaryCodeOutcome::Rejected => {
                            self.saved_run_review.message =
                                "Review mark rejected; reload the current capture.".into();
                            self.saved_run_review.run = None;
                        }
                        OrdinaryCodeOutcome::Unknown => {
                            self.saved_run_review.unknown = true;
                            self.saved_run_review.message="Review mark outcome is unknown. Reopen the source before retrying.".into();
                        }
                    }
                }
                _ => {
                    self.saved_run_review.unknown = true;
                    self.saved_run_review.message =
                        "Review mark could not be confirmed. Reopen the source before retrying."
                            .into();
                }
            }
            return true;
        }
        if !self.run_review_current() {
            self.saved_run_review.run = None;
            self.saved_run_review.message =
                "Selected source changed; reload saved captures.".into();
            return true;
        }
        let value = result
            .ok()
            .filter(|r| r.error.is_none())
            .and_then(|r| r.result);
        match (kind, value) {
            (
                Read::Index,
                Some(OrdinaryCodeResult::CodeReviewFile(OrdinaryCodeData::Inline(value))),
            ) => {
                let partial = serde_json::to_value(&value).map_or(true, |v| incomplete_projection(&v));
                if let OrdinaryCodeData::Inline(files) = value.files {
                    for file in files {
                        if let OrdinaryCodeData::Inline(history) = file.history {
                            for row in history {
                                if !self.saved_run_review.runs.contains(&row.run_id)
                                    && self.saved_run_review.runs.len() < 20
                                {
                                    self.saved_run_review.runs.push(row.run_id);
                                }
                            }
                        }
                    }
                }
                self.saved_run_review.message = if partial {
                    "Some saved file history exceeds the inline limit. Only complete inline capture IDs are listed; missing entries are not proof of no captures.".into()
                } else if self.saved_run_review.runs.is_empty() {
                    "No saved run captures are available in this file history. New manual work does not create a run capture.".into()
                } else {
                    "Choose a saved captured run. Acceptance remains unavailable without original preview and check evidence.".into()
                };
            }
            (
                Read::Run(id),
                Some(OrdinaryCodeResult::CodeReviewRun(OrdinaryCodeData::Inline(value))),
            ) if value.run_id == id => {
                self.saved_run_review.message = if value.status == "complete" {
                    "Saved capture loaded; marks are separate from acceptance.".into()
                } else {
                    value
                        .reason
                        .clone()
                        .unwrap_or_else(|| "The original source capture is unavailable.".into())
                };
                self.saved_run_review.run = Some(value);
            }
            (
                Read::Feedback,
                Some(OrdinaryCodeResult::CodeReviewFeedback(OrdinaryCodeData::Inline(value))),
            ) => {
                if let OrdinaryCodeData::Inline(text) = value.text {
                    self.saved_run_review.feedback = Some(text);
                    self.saved_run_review.message="Captured-line feedback prepared. Copy it to use elsewhere; nothing was sent or queued.".into();
                }
            }
            _ => {
                self.saved_run_review.message="The original source could not return a complete current review. Reload captures.".into();
                if !mutation {
                    self.saved_run_review.run = None;
                }
            }
        }
        true
    }
    pub(super) fn saved_run_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let state = &self.saved_run_review;
        let blocked = busy
            || state.pending.is_some()
            || state.unknown
            || self.stale
            || self.actor_stopped
            || self.closing;
        panel = panel
            .child(
                Button::new("ordinary.capture.load")
                    .label("Load saved run captures")
                    .disabled(
                        blocked
                            || self.dirty()
                            || !self.available(OrdinaryCodeMethod::CodeReviewFile),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.load_run_review_index();
                        cx.notify();
                    })),
            )
            .child(
                div().id("ordinary.capture.status")
                    .role(Role::Label)
                    .aria_value(state.message.clone())
                    .child(state.message.clone()),
            );
        if !self.run_review_current() {
            return panel;
        }
        for (index, id) in state.runs.iter().enumerate() {
            let id = id.clone();
            panel = panel.child(
                Button::new(SharedString::from(format!("ordinary.capture.run.{index}")))
                    .label(format!("Read captured run {}", index + 1))
                    .disabled(blocked)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.load_saved_run(id.clone(), window, cx);
                        cx.notify();
                    })),
            );
        }
        let Some(run) = &state.run else { return panel };
        panel = panel.child(div().child(format!(
            "Original capture: {} · revision {} · omitted files {}",
            run.run_id,
            run.revision.as_deref().unwrap_or("unavailable"),
            run.omitted_files.unwrap_or(0)
        )));
        let OrdinaryCodeData::Inline(files) = &run.files else {
            return panel
                .child("Capture is too large for this inline review; actions are unavailable.");
        };
        if files.is_empty() {
            return panel.child("This capture contains no reviewable files.");
        }
        let Some(file) = files.get(state.file) else {
            return panel;
        };
        let count = files.len();
        let allowed = run.status == "complete"
            && file.stale != Some(true)
            && serde_json::to_value(run).is_ok_and(|v| !incomplete_projection(&v));
        panel = panel
            .child(div().child(format!(
                "Captured file {} of {count}: {} · {}",
                state.file + 1,
                file.path,
                if file.stale == Some(true) {
                    "stale"
                } else if file.reviewed == Some(true) {
                    "reviewed"
                } else {
                    "not reviewed"
                }
            )))
            .child(
                Button::new("ordinary.capture.file.previous")
                    .label("Previous captured file")
                    .disabled(blocked || state.file == 0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.saved_run_review.file = this.saved_run_review.file.saturating_sub(1);
                        this.saved_run_review.part = 0;
                        this.saved_run_review.feedback = None;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("ordinary.capture.file.next")
                    .label("Next captured file")
                    .disabled(blocked || state.file + 1 >= count)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.saved_run_review.file + 1 < count {
                            this.saved_run_review.file += 1;
                            this.saved_run_review.part = 0;
                            this.saved_run_review.feedback = None;
                        }
                        cx.notify();
                    })),
            );
        let text = text_side(file, state.after);
        let chunks = text.map(accessible_message_chunks).unwrap_or_default();
        let parts = chunks.len();
        panel = panel.child(
            Button::new("ordinary.capture.side")
                .label(if state.after {
                    "Show captured before"
                } else {
                    "Show captured after"
                })
                .disabled(blocked)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.saved_run_review.after = !this.saved_run_review.after;
                    this.saved_run_review.part = 0;
                    this.saved_run_review.feedback = None;
                    cx.notify();
                })),
        );
        if let Some(chunk) = chunks.get(state.part) {
            panel = panel
                .child(div().child(format!(
                    "{} · text part {} of {parts}\n{chunk}",
                    if state.after { "After" } else { "Before" },
                    state.part + 1
                )))
                .child(
                    Button::new("ordinary.capture.text.previous")
                        .label("Previous text part")
                        .disabled(blocked || state.part == 0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.saved_run_review.part =
                                this.saved_run_review.part.saturating_sub(1);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("ordinary.capture.text.next")
                        .label("Next text part")
                        .disabled(blocked || state.part + 1 >= parts)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.saved_run_review.part + 1 < parts {
                                this.saved_run_review.part += 1;
                            }
                            cx.notify();
                        })),
                );
        } else {
            panel = panel.child(
                "Captured text is missing, binary, omitted, or not fully loaded on this side.",
            );
        }
        panel = panel.child(
            Button::new("ordinary.capture.mark")
                .label(if file.reviewed == Some(true) {
                    "Mark file unreviewed"
                } else {
                    "Mark file reviewed"
                })
                .disabled(
                    blocked || !allowed || !self.available(OrdinaryCodeMethod::CodeReviewMark),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.mark_saved_run();
                    cx.notify();
                })),
        );
        if let (Some(note), Some(start), Some(end)) = (&state.note, &state.start, &state.end) {
            panel = panel
                .child(Input::new(start).aria_label("Captured feedback start line"))
                .child(Input::new(end).aria_label("Captured feedback end line"))
                .child(Input::new(note).aria_label("Captured line feedback note"))
                .child(
                    Button::new("ordinary.capture.feedback")
                        .label("Prepare captured-line feedback")
                        .disabled(
                            blocked
                                || !allowed
                                || text.is_none()
                                || !self.available(OrdinaryCodeMethod::CodeReviewFeedback),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.prepare_saved_run_feedback(window, cx);
                            cx.notify();
                        })),
                );
        }
        if let Some(text) = &state.feedback {
            panel = panel.child(div().child(text.clone())).child(
                Button::new("ordinary.capture.feedback.copy")
                    .label("Copy prepared feedback")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(text) = &this.saved_run_review.feedback {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        }
                        cx.notify();
                    })),
            );
        }
        panel
    }
    fn mark_saved_run(&mut self) {
        if !self.run_review_current() {
            return;
        }
        let state = &self.saved_run_review;
        let Some((owner, selection, _)) = &state.owner else {
            return;
        };
        let Some(run) = &state.run else { return };
        let Some(file) = inline_file(run, state.file) else {
            return;
        };
        let Some(revision) = &run.revision else {
            return;
        };
        let p = OrdinaryCodeReviewMarkParams {
            target: OrdinaryCodeReviewMarkParamsTarget {
                project_id: owner.project_id.clone(),
                task_id: owner.task_id.clone(),
            },
            expected: OrdinaryCodeReviewMarkParamsExpected {
                selection: selection.clone(),
            },
            task_id: run.task_id.clone(),
            run_id: run.run_id.clone(),
            revision: revision.clone(),
            path: file.path.clone(),
            reviewed: file.reviewed != Some(true),
        };
        self.run_review_send(
            Read::Mark(p.clone()),
            OrdinaryCodeOperation::CodeReviewMark(p),
        );
    }
    fn prepare_saved_run_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.run_review_current() {
            return;
        }
        let state = &self.saved_run_review;
        let (Some(note), Some(start), Some(end)) = (&state.note, &state.start, &state.end) else {
            return;
        };
        if [note, start, end].into_iter().any(|field| {
            field.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        }) {
            return;
        }
        let note = note.read(cx).value().to_string();
        let start = start.read(cx).value().parse::<u64>();
        let end = end.read(cx).value().parse::<u64>();
        let (Ok(start), Ok(end)) = (start, end) else {
            self.saved_run_review.message = "Enter whole captured line numbers.".into();
            return;
        };
        if start == 0
            || end < start
            || end - start > 500
            || note.trim().is_empty()
            || note.encode_utf16().count() > 4000
        {
            self.saved_run_review.message =
                "Choose 1–501 captured lines and a note of at most 4,000 characters.".into();
            return;
        }
        let Some(run) = &state.run else { return };
        let Some(file) = inline_file(run, state.file) else {
            return;
        };
        let Some(revision) = &run.revision else {
            return;
        };
        let p = OrdinaryCodeReviewFeedbackParams {
            task_id: run.task_id.clone(),
            run_id: run.run_id.clone(),
            revision: revision.clone(),
            path: file.path.clone(),
            side: if state.after {
                OrdinaryCodeReviewFeedbackParamsSide::V1
            } else {
                OrdinaryCodeReviewFeedbackParamsSide::V0
            },
            start,
            end,
            note,
        };
        self.saved_run_review.feedback = None;
        self.run_review_send(Read::Feedback, OrdinaryCodeOperation::CodeReviewFeedback(p));
    }
}
