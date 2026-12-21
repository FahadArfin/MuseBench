use super::*;
#[derive(Default)]
pub(super) struct OutputUi {
    owner: Option<(Target, String, u64)>,
    items: Vec<OrdinaryCodeOutputSummary>,
    selected: Option<OrdinaryCodeOutputSelection>,
    offset: Option<Entity<InputState>>,
    query: Option<Entity<InputState>>,
    back: Vec<u64>,
    last_query: String,
    message: String,
    loaded: bool,
}
pub(super) struct Request {
    target: Target,
    selection: String,
    epoch: u64,
    id: Option<String>,
    offset: u64,
    query: String,
    previous: Option<u64>,
    back: bool,
}
fn next_offset(row: &OrdinaryCodeOutputSelection) -> Option<u64> {
    let OrdinaryCodeData::Inline(text) = &row.text else {
        return None;
    };
    row.offset
        .checked_add(text.encode_utf16().count() as u64)
        .filter(|end| *end > row.offset && *end < row.length)
}
fn input_offset(value: &str) -> Option<u64> {
    if value.len() > 7 || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok().filter(|v| *v <= 1048576)
}
impl OrdinaryCodeView {
    fn output_current(&self) -> bool {
        !self.closing
            && !self.stale
            && !self.actor_stopped
            && self.pending.is_none()
            && self
                .captured_outputs
                .owner
                .as_ref()
                .is_some_and(|(o, s, e)| {
                    *e == self.event_epoch
                        && self.snapshot.as_ref().is_some_and(|snapshot| {
                            snapshot.selection == *s
                                && snapshot.active.as_ref().is_some_and(|a| {
                                    a.project_id == o.project_id && a.task_id == o.task_id
                                })
                        })
                })
    }
    fn load_output_index(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing
            || self.stale
            || self.actor_stopped
            || self.pending.is_some()
            || !self.available(OrdinaryCodeMethod::CodeOutputRead)
        {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(owner) = snapshot.active.clone().filter(|t| t.task_id.is_some()) else {
            return;
        };
        self.captured_outputs.owner = Some((owner, snapshot.selection.clone(), self.event_epoch));
        self.captured_outputs.items.clear();
        self.captured_outputs.loaded = false;
        self.captured_outputs.selected = None;
        self.captured_outputs.back.clear();
        if self.captured_outputs.offset.is_none() {
            self.captured_outputs.offset = Some(cx.new(|cx| {
                InputState::new(window, cx)
                    .validate(|text, _| text.is_empty() || input_offset(text).is_some())
            }));
        }
        if self.captured_outputs.query.is_none() {
            self.captured_outputs.query = Some(cx.new(|cx| {
                InputState::new(window, cx).validate(|text, _| text.encode_utf16().count() <= 200)
            }));
        }
        self.read_output(None, 0, String::new(), None, false);
    }
    fn read_output(
        &mut self,
        id: Option<String>,
        offset: u64,
        query: String,
        previous: Option<u64>,
        back: bool,
    ) {
        if !self.output_current()
            || offset > 1048576
            || query.encode_utf16().count() > 200
            || !self.available(OrdinaryCodeMethod::CodeOutputRead)
        {
            return;
        }
        if id.as_ref().is_some_and(|id| {
            !self.captured_outputs.items.iter().any(|r| r.id == *id)
                || !musebench_core::protocol::valid_identifier(id)
        }) {
            return;
        }
        let Some((target, selection, epoch)) = &self.captured_outputs.owner else {
            return;
        };
        let Some(task_id) = target.task_id.clone() else {
            return;
        };
        let request = Request {
            target: target.clone(),
            selection: selection.clone(),
            epoch: *epoch,
            id: id.clone(),
            offset,
            query: query.clone(),
            previous,
            back,
        };
        self.captured_outputs.message = "Reading original retained SQLite output…".into();
        self.send(
            Pending::CapturedOutput(request),
            OrdinaryCodeOperation::CodeOutputRead(OrdinaryCodeOutputReadParams {
                task_id,
                id,
                offset: Some(offset),
                query: (!query.is_empty()).then_some(query),
            }),
        );
    }
    fn output_find(&mut self, next: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.output_current() {
            return;
        }
        let (Some(query), Some(offset), Some(selected)) = (
            &self.captured_outputs.query,
            &self.captured_outputs.offset,
            &self.captured_outputs.selected,
        ) else {
            return;
        };
        if query.update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || offset.update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
        {
            return;
        }
        let query = query.read(cx).value().to_string();
        if query.is_empty() {
            return;
        }
        let offset = if next {
            if query != self.captured_outputs.last_query {
                return;
            }
            let Some(hit) = &selected.r#match else {
                return;
            };
            hit.offset.checked_add(hit.length.max(1))
        } else {
            input_offset(offset.read(cx).value().as_ref())
        };
        if let Some(offset) = offset {
            self.read_output(Some(selected.id.clone()), offset, query, None, false);
        }
    }
    fn output_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.output_current() {
            return;
        }
        let (Some(offset), Some(selected)) = (
            &self.captured_outputs.offset,
            &self.captured_outputs.selected,
        ) else {
            return;
        };
        if offset.update(cx, |v, cx| v.marked_text_range(window, cx).is_some()) {
            return;
        }
        if let Some(value) = input_offset(offset.read(cx).value().as_ref()) {
            self.read_output(Some(selected.id.clone()), value, String::new(), None, false);
        }
    }
    pub(super) fn captured_output_failed(&mut self) {
        self.captured_outputs.message=if self.captured_outputs.selected.is_some(){"This retained output read was unavailable or its source changed. Reload the selected chat output index; the last confirmed page is retained."}else{"No output page was confirmed. The source is unavailable or changed; reload the selected chat output index."}.into();
        self.status = self.captured_outputs.message.clone();
    }
    pub(super) fn finish_captured_output(
        &mut self,
        request: Request,
        result: &OrdinaryCodeResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if request.epoch != self.event_epoch
            || !self.snapshot.as_ref().is_some_and(|s| {
                s.selection == request.selection
                    && s.active.as_ref().is_some_and(|t| {
                        t.project_id == request.target.project_id
                            && t.task_id == request.target.task_id
                    })
            })
        {
            self.captured_outputs = Default::default();
            return;
        }
        let OrdinaryCodeResult::CodeOutputRead(OrdinaryCodeData::Inline(value)) = result else {
            self.captured_output_failed();
            return;
        };
        let OrdinaryCodeData::Inline(items) = &value.items else {
            self.captured_output_failed();
            return;
        };
        if items.len() > 32 || value.selected.as_ref().map(|r| &r.id) != request.id.as_ref() {
            self.captured_output_failed();
            return;
        }
        if request.back {
            self.captured_outputs.back.pop();
        } else if let Some(previous) = request.previous {
            if self.captured_outputs.back.len() >= 512 {
                self.captured_output_failed();
                return;
            }
            self.captured_outputs.back.push(previous);
        } else {
            self.captured_outputs.back.clear();
        }
        self.captured_outputs.items = items.clone();
        self.captured_outputs.loaded = true;
        self.captured_outputs.selected = value.selected.clone();
        self.captured_outputs.last_query = request.query.clone();
        let offset = value.selected.as_ref().map(|s| s.offset).unwrap_or(0);
        if let Some(input) = &self.captured_outputs.offset {
            input.update(cx, |v, cx| v.set_value(offset.to_string(), window, cx));
        }
        self.captured_outputs.message = if !request.query.is_empty()
            && value.selected.as_ref().is_some_and(|s| s.r#match.is_none())
        {
            format!(
                "No literal match at or after UTF-16 offset {}. This is retained output, not a new execution result.",
                request.offset
            )
        } else {
            "Original retained output only. No command was started; no stored output was changed. The original index exposes its most recent 32 records.".into()
        };
    }
    pub(super) fn captured_output_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel = panel.child(
            Button::new("ordinary.output.index")
                .label("Read retained captured outputs")
                .disabled(
                    busy || self.stale
                        || self.actor_stopped
                        || self.active().is_none_or(|t| t.task_id.is_none())
                        || !self.available(OrdinaryCodeMethod::CodeOutputRead),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.load_output_index(window, cx);
                    cx.notify();
                })),
        );
        if self.captured_outputs.owner.is_none() {
            return panel;
        }
        panel = panel.child(
            div()
                .id("ordinary.output.status")
                .role(Role::Status)
                .aria_label(self.captured_outputs.message.clone())
                .child(self.captured_outputs.message.clone()),
        );
        if let Some((owner, _, _)) = &self.captured_outputs.owner {
            let project = self
                .projects
                .iter()
                .find(|p| p.id == owner.project_id)
                .map(|p| p.name.as_str())
                .unwrap_or("Selected project");
            let task = self
                .tasks
                .iter()
                .find(|t| Some(&t.id) == owner.task_id.as_ref())
                .map(|t| t.title.as_str())
                .unwrap_or("Selected chat");
            panel=panel.child(div().id("ordinary.output.source").role(Role::Heading).child(format!("Retained outputs from {project} / {task}"))).child(div().child("Literal search is case-insensitive. Positions and page offsets use the original UTF-16 text."));
        }
        let blocked = busy || !self.output_current();
        if self.captured_outputs.loaded && self.captured_outputs.items.is_empty() {
            panel =
                panel.child(div().child("No output records were returned for this selected chat."));
        }
        for (index, item) in self.captured_outputs.items.iter().enumerate() {
            let id = item.id.clone();
            panel = panel.child(
                Button::new(SharedString::from(format!("ordinary.output.item.{index}")))
                    .label(format!(
                        "{} · {} · {} retained / {} received UTF-16 units",
                        item.label, item.status, item.length, item.received
                    ))
                    .disabled(blocked || !musebench_core::protocol::valid_identifier(&id))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.read_output(Some(id.clone()), 0, String::new(), None, false);
                        cx.notify();
                    })),
            );
        }
        let Some(selected) = &self.captured_outputs.selected else {
            return panel;
        };
        let text = match &selected.text {
            OrdinaryCodeData::Inline(t) => t.as_str(),
            _ => "",
        };
        let end = selected.offset + text.encode_utf16().count() as u64;
        let summary = format!(
            "{} · status {} · UTF-16 range {}–{} of {} retained; {} received. Capture truncated: {}. Source reported truncation: {}.{}",
            selected.label,
            selected.status,
            selected.offset,
            end,
            selected.length,
            selected.received,
            selected.capture_truncated,
            selected.source_truncated,
            if selected.status == "expired" {
                " The original retention policy expired this body; its historical content is unavailable."
            } else {
                ""
            }
        );
        panel = panel.child(
            div()
                .id("ordinary.output.metadata")
                .role(Role::Status)
                .aria_label(summary.clone())
                .child(summary),
        );
        if let Some(input) = &self.captured_outputs.offset {
            panel = panel.child(
                Input::new(input)
                    .aria_label("Captured output UTF-16 offset")
                    .disabled(blocked),
            );
        }
        panel = panel.child(
            Button::new("ordinary.output.goto")
                .label("Read text at offset")
                .disabled(blocked)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.output_goto(window, cx);
                    cx.notify();
                })),
        );
        if let Some(query) = &self.captured_outputs.query {
            panel = panel.child(
                Input::new(query)
                    .aria_label("Find literal text in retained output")
                    .disabled(blocked),
            );
        }
        panel = panel
            .child(
                Button::new("ordinary.output.find")
                    .label("Find literal text from offset")
                    .disabled(blocked)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.output_find(false, window, cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("ordinary.output.find.next")
                    .label("Find next literal match")
                    .disabled(blocked || selected.r#match.is_none())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.output_find(true, window, cx);
                        cx.notify();
                    })),
            );
        if let Some(hit) = &selected.r#match {
            panel = panel.child(div().id("ordinary.output.match").role(Role::Status).child(
                format!(
                    "Literal match at original UTF-16 offset {}, length {}.",
                    hit.offset, hit.length
                ),
            ));
        }
        if let Some(previous) = self.captured_outputs.back.last() {
            let offset = *previous;
            let id = selected.id.clone();
            panel = panel.child(
                Button::new("ordinary.output.previous")
                    .label("Previous captured text page")
                    .disabled(blocked)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.read_output(Some(id.clone()), offset, String::new(), None, true);
                        cx.notify();
                    })),
            );
        }
        if let Some(offset) = next_offset(selected) {
            let id = selected.id.clone();
            let previous = selected.offset;
            panel = panel.child(
                Button::new("ordinary.output.next")
                    .label("Next captured text page")
                    .disabled(blocked || self.captured_outputs.back.len() >= 512)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.read_output(
                            Some(id.clone()),
                            offset,
                            String::new(),
                            Some(previous),
                            false,
                        );
                        cx.notify();
                    })),
            );
        }
        let mut body = div()
            .id("ordinary.output.body")
            .role(Role::Group)
            .aria_label(format!(
                "Retained captured output {} at original UTF-16 offset {}",
                selected.label, selected.offset
            ))
            .max_h(px(280.))
            .overflow_y_scroll();
        if text.is_empty() {
            body = body.child(if selected.status == "expired" {
                "Expired output body is unavailable."
            } else {
                "No retained text in this page."
            });
        } else {
            for part in accessible_message_chunks(text) {
                body = body.child(div().child(part));
            }
        }
        panel.child(body)
    }
}
#[cfg(test)]
mod tests {
    use super::{input_offset, next_offset, OrdinaryCodeOutputSelection};
    use serde_json::json;
    #[test]
    fn captured_output_paging_uses_original_utf16_offsets_and_stops_at_the_retained_end() {
        let row:OrdinaryCodeOutputSelection=serde_json::from_value(json!({"id":"o","label":"output","status":"completed","received":8,"length":8,"captureTruncated":false,"sourceTruncated":false,"offset":0,"text":"🧭é","match":null})).unwrap();
        assert_eq!(next_offset(&row), Some(3));
        assert_eq!(input_offset("1048576"), Some(1048576));
        assert_eq!(input_offset("1048577"), None);
        let mut last = row;
        last.offset = 5;
        assert_eq!(next_offset(&last), None);
    }
}
