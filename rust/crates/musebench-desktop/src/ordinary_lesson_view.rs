use super::*;
use serde_json::{json, Value};
struct Field {
    input: Entity<TextareaState>,
    _subscription: Subscription,
}
fn field(window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> Field {
    let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 6));
    let subscription = cx.subscribe(&input, |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    });
    Field {
        input,
        _subscription: subscription,
    }
}
struct Editor {
    title: Field,
    text: Field,
    applicability: Field,
    review: Option<Value>,
}
struct Review {
    owner: Target,
    selection: String,
    epoch: u64,
    project: Value,
}
enum Request {
    Message(String),
    Mutation,
}
#[derive(Default)]
pub(super) struct LessonUi {
    review: Option<Review>,
    source_index: usize,
    lesson_index: usize,
    source: Option<(String, String)>,
    editor: Option<Editor>,
    decision: Option<(String, String)>,
    pending: Option<(Request, OrdinaryTicket)>,
    unknown: bool,
    status: String,
}
impl LessonUi {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn blocks_close(&self) -> bool {
        self.busy() || self.editor.is_some()
    }
}
fn complete(v: &Value) -> bool {
    match v {
        Value::Object(o) => {
            o.get("kind").and_then(Value::as_str) != Some("contentRef")
                && o.get("truncated") != Some(&Value::Bool(true))
                && o.values().all(complete)
        }
        Value::Array(a) => a.iter().all(complete),
        _ => true,
    }
}
impl OrdinaryCodeView {
    fn lesson_current(&self) -> bool {
        !self.stale
            && !self.closing
            && !self.actor_stopped
            && self.lesson_ui.review.as_ref().is_some_and(|r| {
                r.epoch == self.event_epoch
                    && self.snapshot.as_ref().is_some_and(|s| {
                        s.selection == r.selection
                            && s.active.as_ref().is_some_and(|a| {
                                a.project_id == r.owner.project_id && a.task_id == r.owner.task_id
                            })
                    })
            })
    }
    fn lesson_review_project(&mut self) {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let Some(owner) = self.active() else {
            return;
        };
        let Some(project) = self
            .projects
            .iter()
            .find(|p| p.id == owner.project_id)
            .and_then(|p| serde_json::to_value(p).ok())
        else {
            return;
        };
        if !complete(&project)
            || !project["lessons"].is_array()
            || project
                .get("instructions")
                .is_some_and(|v| !v.is_null() && !v.is_string())
        {
            self.lesson_ui.status="Load complete project instructions and lessons first. Large or incomplete records remain read-only.".into();
            return;
        }
        self.lesson_ui.review = Some(Review {
            owner,
            selection: snapshot.selection.clone(),
            epoch: self.event_epoch,
            project,
        });
        self.lesson_ui.source_index = 0;
        self.lesson_ui.lesson_index = 0;
        self.lesson_ui.source = None;
        self.lesson_ui.decision = None;
        self.lesson_ui.status="Project instructions and lesson list reviewed. Choose a saved source message to propose, or review an existing lesson decision.".into();
    }
    fn lesson_request(&mut self, kind: Request, operation: OrdinaryCodeOperation) {
        if self.pending.is_some()
            || self.lesson_ui.busy()
            || self.lesson_ui.unknown
            || !self.lesson_current()
        {
            return;
        }
        match self.actor.submit(operation) {
            Ok(ticket) => self.lesson_ui.pending = Some((kind, ticket)),
            Err(_) => self.lesson_ui.status = "Lesson request was not admitted.".into(),
        }
    }
    fn lesson_read_source(&mut self) {
        let Some(row) = self.history.get(self.lesson_ui.source_index) else {
            return;
        };
        if row.capture_truncated {
            return;
        }
        let id = row.id.clone();
        let body_ref = row.body_ref.clone();
        self.lesson_ui.source = None;
        self.lesson_request(
            Request::Message(id),
            OrdinaryCodeOperation::MessageTextRead(OrdinaryMessageTextReadParams {
                body_ref,
                cursor: None,
            }),
        );
    }
    fn lesson_fields(e: &Editor, cx: &App) -> Value {
        json!({"title":e.title.input.read(cx).value().trim(),"text":e.text.input.read(cx).value().trim(),"applicability":e.applicability.input.read(cx).value().trim()})
    }
    fn lesson_submit(&mut self, method: &str, extra: Value) {
        let Some(r) = &self.lesson_ui.review else {
            return;
        };
        let mut params = json!({"target":r.owner,"expected":{"selection":r.selection},"projectId":r.owner.project_id});
        if let (Some(to), Some(from)) = (params.as_object_mut(), extra.as_object()) {
            to.extend(from.clone());
        }
        match serde_json::from_value::<OrdinaryCodeOperation>(
            json!({"method":method,"params":params}),
        ) {
            Ok(operation) => self.lesson_request(Request::Mutation, operation),
            Err(_) => {
                self.lesson_ui.status =
                    "Use a title of 1–100 characters, lesson of 1–1500, and applicability of 1–200."
                        .into()
            }
        }
    }
    pub(super) fn poll_lessons(&mut self) -> bool {
        let Some((kind, ticket)) = self.lesson_ui.pending.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.lesson_ui.pending = Some((kind, ticket));
            return false;
        };
        let value = result
            .ok()
            .filter(|r| r.error.is_none())
            .and_then(|r| r.result);
        match kind {
            Request::Message(id) => {
                if !self.lesson_current() {
                    self.lesson_ui.status =
                        "Source selection changed. Reload the project review.".into();
                    return true;
                }
                if let Some(OrdinaryCodeResult::MessageTextRead(OrdinaryCodeData::Inline(
                    OrdinaryCodeTextChunk::History(chunk),
                ))) = value
                {
                    if chunk.next_cursor.is_none()
                        && !chunk.capture_truncated
                        && !chunk.text.trim().is_empty()
                        && chunk.text.encode_utf16().count() <= 12000
                    {
                        self.lesson_ui.source = Some((id, chunk.text));
                        self.lesson_ui.status="Complete saved source message loaded. Review it before proposing guidance.".into();
                        return true;
                    }
                }
                self.lesson_ui.status="A complete saved message of at most 12000 characters is required. Truncated or longer captures remain read-only.".into();
            }
            Request::Mutation => {
                match value
                    .as_ref()
                    .and_then(|r| r.mutation_identity())
                    .map(|r| r.outcome)
                {
                    Some(OrdinaryCodeOutcome::Applied) => {
                        self.lesson_ui.editor = None;
                        self.lesson_ui.decision = None;
                        self.lesson_ui.source = None;
                        self.lesson_ui.review = None;
                        self.lesson_ui.status="Original lesson change saved. Reload project instructions and lessons to review the result.".into();
                        self.refresh();
                    }
                    Some(OrdinaryCodeOutcome::Rejected) => {
                        self.lesson_ui.status="Lesson change rejected: source, instructions, selection or lesson status changed. Keep or discard your text and reload.".into();
                        self.stale = true;
                    }
                    _ => {
                        self.lesson_ui.unknown = true;
                        self.lesson_ui.status="Lesson outcome is unknown. Keep your text and reopen the source before another attempt.".into();
                        self.stale = true;
                    }
                }
            }
        }
        true
    }
    pub(super) fn lesson_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let blocked = busy
            || self.lesson_ui.busy()
            || self.lesson_ui.unknown
            || self.closing
            || self.actor_stopped
            || self.stale;
        panel = panel
            .child(div().child("Reviewed project lessons"))
            .child(
                div().id("ordinary.lesson.status")
                    .role(Role::Status)
                    .aria_label(self.lesson_ui.status.clone())
                    .child(self.lesson_ui.status.clone()),
            )
            .child(
                Button::new("ordinary.lesson.review.project")
                    .label("Review loaded instructions and lessons")
                    .disabled(
                        blocked
                            || self.lesson_ui.editor.is_some()
                            || !self.available(OrdinaryCodeMethod::CodeLessonDecide),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.lesson_review_project();
                        cx.notify();
                    })),
            );
        if !self.lesson_current() {
            panel = panel.child("The selected source changed. These retained edits belong to the previous review; discard them or keep them for copying. Reload before proposing.");
            if self.lesson_ui.editor.is_none() {
                return panel;
            }
        }
        let blocked = blocked || !self.lesson_current();
        let r = self.lesson_ui.review.as_ref().unwrap();
        for chunk in accessible_message_chunks(r.project["instructions"].as_str().unwrap_or("")) {
            panel = panel.child(div().child(format!("Reviewed project instructions\n{chunk}")));
        }
        if let Some(editor) = &self.lesson_ui.editor {
            panel = panel
                .child(
                    Textarea::new(&editor.title.input)
                        .aria_label("Lesson title")
                        .disabled(blocked),
                )
                .child(
                    Textarea::new(&editor.text.input)
                        .aria_label("Lesson guidance")
                        .disabled(blocked),
                )
                .child(
                    Textarea::new(&editor.applicability.input)
                        .aria_label("Lesson applicability")
                        .disabled(blocked),
                );
            if let Some(proposed) = &editor.review {
                panel=panel.child(div().child(format!("Proposed lesson: {}\n{}\nApplies to: {}\nThis only proposes guidance; accepting it is a separate action.",proposed["title"].as_str().unwrap_or(""),proposed["text"].as_str().unwrap_or(""),proposed["applicability"].as_str().unwrap_or(""))));
                let unchanged = *proposed == Self::lesson_fields(editor, cx);
                panel = panel.child(
                    Button::new("ordinary.lesson.propose.confirm")
                        .label("Confirm propose lesson")
                        .disabled(blocked || !unchanged)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let Some(e) = this.lesson_ui.editor.as_ref() else {
                                return;
                            };
                            if [&e.title, &e.text, &e.applicability].iter().any(|f| {
                                f.input
                                    .update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
                            }) {
                                return;
                            }
                            let value = Self::lesson_fields(e, cx);
                            if e.review.as_ref() != Some(&value) {
                                return;
                            }
                            let Some((message_id, _)) = &this.lesson_ui.source else {
                                return;
                            };
                            let Some(task_id) = this.active().and_then(|a| a.task_id) else {
                                return;
                            };
                            let mut extra = value;
                            extra["messageId"] = json!(message_id);
                            extra["taskId"] = json!(task_id);
                            this.lesson_submit("code.lesson.propose", extra);
                            cx.notify();
                        })),
                );
            }
            panel = panel
                .child(
                    Button::new("ordinary.lesson.propose.review")
                        .label("Review lesson proposal")
                        .disabled(blocked)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let Some(e) = this.lesson_ui.editor.as_ref() else {
                                return;
                            };
                            if [&e.title, &e.text, &e.applicability].iter().any(|f| {
                                f.input
                                    .update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
                            }) {
                                return;
                            }
                            let value = Self::lesson_fields(e, cx);
                            this.lesson_ui.editor.as_mut().unwrap().review = Some(value);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("ordinary.lesson.propose.cancel")
                        .label("Discard lesson proposal")
                        .disabled(self.lesson_ui.busy())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.lesson_ui.editor = None;
                            cx.notify();
                        })),
                );
        } else {
            if let Some(row) = self.history.get(self.lesson_ui.source_index) {
                panel = panel
                    .child(div().child(format!(
                        "Saved source message {} of {} · {}\n{}",
                        self.lesson_ui.source_index + 1,
                        self.history.len(),
                        row.role,
                        row.text_preview
                    )))
                    .child(
                        Button::new("ordinary.lesson.source.read")
                            .label("Read this saved source message")
                            .disabled(blocked || row.capture_truncated || r.owner.task_id.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.lesson_read_source();
                                cx.notify();
                            })),
                    );
                for (next, id, label) in [
                    (
                        false,
                        "ordinary.lesson.source.previous",
                        "Previous source message",
                    ),
                    (true, "ordinary.lesson.source.next", "Next source message"),
                ] {
                    let count = self.history.len();
                    panel = panel.child(
                        Button::new(id)
                            .label(label)
                            .disabled(
                                blocked
                                    || if next {
                                        self.lesson_ui.source_index + 1 >= count
                                    } else {
                                        self.lesson_ui.source_index == 0
                                    },
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if next {
                                    this.lesson_ui.source_index = (this.lesson_ui.source_index + 1)
                                        .min(count.saturating_sub(1));
                                } else {
                                    this.lesson_ui.source_index =
                                        this.lesson_ui.source_index.saturating_sub(1);
                                }
                                this.lesson_ui.source = None;
                                cx.notify();
                            })),
                    );
                }
            } else {
                panel = panel
                    .child("Load saved history for the selected chat to choose a lesson source.");
            }
            if self.lesson_ui.source.is_some() {
                panel = panel.child(
                    Button::new("ordinary.lesson.propose.open")
                        .label("Propose lesson from this message")
                        .disabled(blocked || !self.available(OrdinaryCodeMethod::CodeLessonPropose))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.lesson_ui.editor = Some(Editor {
                                title: field(window, cx),
                                text: field(window, cx),
                                applicability: field(window, cx),
                                review: None,
                            });
                            this.lesson_ui.decision = None;
                            cx.notify();
                        })),
                );
            }
            if let Some(rows) = r.project["lessons"].as_array() {
                if let Some(row) = rows.get(self.lesson_ui.lesson_index) {
                    panel = panel.child(div().child(format!(
                        "Lesson {} of {} · {} · {}\n{}\nApplies to {}",
                        self.lesson_ui.lesson_index + 1,
                        rows.len(),
                        row["title"].as_str().unwrap_or(""),
                        row["status"].as_str().unwrap_or(""),
                        row["text"].as_str().unwrap_or(""),
                        row["applicability"].as_str().unwrap_or("")
                    )));
                    for (next, id, label) in [
                        (false, "ordinary.lesson.previous", "Previous saved lesson"),
                        (true, "ordinary.lesson.next", "Next saved lesson"),
                    ] {
                        let count = rows.len();
                        panel = panel.child(
                            Button::new(id)
                                .label(label)
                                .disabled(
                                    blocked
                                        || if next {
                                            self.lesson_ui.lesson_index + 1 >= count
                                        } else {
                                            self.lesson_ui.lesson_index == 0
                                        },
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if next {
                                        this.lesson_ui.lesson_index = (this.lesson_ui.lesson_index
                                            + 1)
                                        .min(count.saturating_sub(1));
                                    } else {
                                        this.lesson_ui.lesson_index =
                                            this.lesson_ui.lesson_index.saturating_sub(1);
                                    }
                                    this.lesson_ui.decision = None;
                                    cx.notify();
                                })),
                        );
                    }
                    for decision in ["accept", "reject", "revoke"] {
                        let allowed = if decision == "revoke" {
                            row["status"] == "accepted"
                        } else {
                            row["status"] == "proposed"
                        };
                        let id = row["id"].as_str().unwrap_or("").to_owned();
                        panel = panel.child(
                            Button::new(SharedString::from(format!("ordinary.lesson.{decision}")))
                                .label(format!("Review {decision} lesson"))
                                .disabled(blocked || !allowed)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.lesson_ui.decision = Some((id.clone(), decision.into()));
                                    cx.notify();
                                })),
                        );
                    }
                }
            }
            if let Some((id, decision)) = &self.lesson_ui.decision {
                let id = id.clone();
                let decision = decision.clone();
                panel=panel.child(div().child(format!("Confirm {decision}: accept appends this lesson to current project instructions; reject changes only its status; revoke removes only its original intact lesson block. Other guidance is retained.")))
    .child(Button::new("ordinary.lesson.decide.confirm").label("Confirm lesson decision").disabled(blocked).on_click(cx.listener(move|this,_,_,cx|{this.lesson_submit("code.lesson.decide",json!({"id":id,"decision":decision}));cx.notify();})))
    .child(Button::new("ordinary.lesson.decide.cancel").label("Cancel lesson decision").disabled(blocked).on_click(cx.listener(|this,_,_,cx|{this.lesson_ui.decision=None;cx.notify();})));
            }
        }
        if let Some((_, text)) = &self.lesson_ui.source {
            for chunk in accessible_message_chunks(text) {
                panel = panel.child(div().child(format!("Reviewed saved source\n{chunk}")));
            }
        }
        panel
    }
}
