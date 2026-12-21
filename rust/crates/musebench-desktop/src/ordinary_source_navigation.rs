use super::*;
use crate::ordinary_code_actor::{DraftFilePage, DraftFileRow};

#[derive(Default)]
pub(super) struct SourceUi {
    page: Option<Page>,
    back: Vec<Page>,
    jump: Option<Jump>,
    line: Option<Entity<InputState>>,
    column: Option<Entity<InputState>>,
    result: Option<OrdinaryCodeSemantic>,
    message: String,
    start_line: usize,
}
#[derive(Clone)]
struct Page {
    file: DraftFileRow,
    text: String,
    line: u64,
    column: u64,
}
struct Jump {
    path: String,
    line: u64,
    column: u64,
    hash: Option<String>,
    back: bool,
}
pub(super) struct Open {
    file: DraftFileRow,
    line: u64,
    column: u64,
    back: bool,
}
impl OrdinaryCodeView {
    fn source_navigation_ready(&self) -> bool {
        !self.closing
            && !self.actor_stopped
            && !self.stale
            && self.pending.is_none()
            && !self.dirty()
            && !self.instructions_dirty()
            && !self.instructions_uncertain
            && !self.memories.dirty()
            && !self.memories.uncertain
    }
    pub(super) fn begin_source_file(
        &mut self,
        file: DraftFileRow,
        line: u64,
        column: u64,
        back: bool,
    ) {
        if !self.source_navigation_ready()
            || !self.available(OrdinaryCodeMethod::CodeContextInspect)
            || !source_file_eligible(&file)
        {
            return;
        }
        let Some(owner) = self.active() else {
            return;
        };
        self.source_navigation.message = "Reading the reviewed original source file…".into();
        let op = OrdinaryCodeOperation::CodeContextInspect(OrdinaryCodeContextInspectParams {
            project_id: owner.project_id,
            task_id: owner.task_id,
            text: String::new(),
            files: vec![OrdinaryCodeContextInspectParamsFilesItem {
                path: file.path.clone(),
                hash: file.hash.clone(),
            }],
            annotations: None,
        });
        self.send(
            Pending::SourceOpen(Open {
                file,
                line,
                column,
                back,
            }),
            op,
        );
    }
    pub(super) fn finish_source_file(
        &mut self,
        open: Open,
        result: &OrdinaryCodeResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attachment = match result {
            OrdinaryCodeResult::CodeContextInspect(OrdinaryCodeData::Inline(context)) => {
                match &context.attachments {
                    OrdinaryCodeData::Inline(rows) if rows.len() == 1 => rows.first(),
                    _ => None,
                }
            }
            _ => None,
        };
        let Some(file) =
            attachment.filter(|f| f.path == open.file.path && f.hash == open.file.hash)
        else {
            self.source_navigation.message =
                "The reviewed source file is unavailable or changed. Review project files again."
                    .into();
            return;
        };
        let OrdinaryCodeData::Inline(text) = &file.text else {
            self.source_navigation.message =
                "This source file exceeds the bounded inline reader.".into();
            return;
        };
        if text.len() > 12000 || text.split('\n').count() > 500 {
            self.source_navigation.message = "This source file exceeds the bounded inline reader.".into();
            return;
        }
        if open.back {
            self.source_navigation.back.pop();
        } else if let Some(old) = self.source_navigation.page.take() {
            if self.source_navigation.back.len() == 16 {
                self.source_navigation.back.remove(0);
            }
            self.source_navigation.back.push(old);
        }
        self.source_navigation.page = Some(Page {
            file: open.file,
            text: text.clone(),
            line: open.line,
            column: open.column,
        });
        self.source_navigation.start_line = usize::try_from(open.line.saturating_sub(6)).unwrap_or(usize::MAX);
        self.source_navigation.result = None;
        let line =
            cx.new(|cx| InputState::new(window, cx).validate(|v, _| source_position(v).is_some()));
        let column =
            cx.new(|cx| InputState::new(window, cx).validate(|v, _| source_position(v).is_some()));
        line.update(cx, |v, cx| v.set_value(open.line.to_string(), window, cx));
        column.update(cx, |v, cx| v.set_value(open.column.to_string(), window, cx));
        self.source_navigation.line = Some(line);
        self.source_navigation.column = Some(column);
        self.source_navigation.message="Read-only original source. Positions are one-based UTF-16. Navigation uses packaged TypeScript without project plugins, tsconfig or standard libraries.".into();
    }
    fn query_source(
        &mut self,
        operation: OrdinaryCodeSourceNavigateParamsOperation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.source_navigation_ready()
            || !self.available(OrdinaryCodeMethod::CodeSourceNavigate)
        {
            return;
        }
        let (Some(line), Some(column)) =
            (&self.source_navigation.line, &self.source_navigation.column)
        else {
            return;
        };
        if line.update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || column.update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
        {
            return;
        }
        let (Some(line), Some(column)) = (
            source_position(line.read(cx).value().as_ref()),
            source_position(column.read(cx).value().as_ref()),
        ) else {
            return;
        };
        let Some(owner) = self.active() else {
            return;
        };
        let Some(page) = self.source_navigation.page.as_mut() else {
            return;
        };
        page.line = line;
        page.column = column;
        let params = OrdinaryCodeSourceNavigateParams {
            project_id: owner.project_id,
            operation,
            path: page.file.path.clone(),
            line,
            column,
        };
        self.source_navigation.result = None;
        self.source_navigation.message = "Reading original local symbol information…".into();
        self.send(
            Pending::SourceQuery,
            OrdinaryCodeOperation::CodeSourceNavigate(params),
        );
    }
    pub(super) fn finish_source_query(&mut self, result: &OrdinaryCodeResult) {
        if let OrdinaryCodeResult::CodeSourceNavigate(OrdinaryCodeData::Inline(value)) = result {
            self.source_navigation.message = format!(
                "{} · snapshot {} · {} files / {} bytes{}",
                value.engine,
                &value.snapshot[..value.snapshot.len().min(12)],
                value.scope.files,
                value.scope.bytes,
                if value.truncated {
                    " · results truncated"
                } else {
                    ""
                }
            );
            self.source_navigation.result = Some(value.clone());
        } else {
            self.source_navigation.message =
                "Navigation was unavailable or its reviewed source changed. Review the file again."
                    .into();
        }
    }
    fn jump_source(
        &mut self,
        path: String,
        line: u64,
        column: u64,
        hash: Option<String>,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.source_navigation_ready() {
            return;
        }
        self.source_navigation.jump = Some(Jump {
            path: path.clone(),
            line,
            column,
            hash,
            back,
        });
        self.source_navigation.message =
            "Reviewing the exact target through the original project file owner…".into();
        self.review_source_path(path, window, cx);
    }
    pub(super) fn source_file_page_ready(&mut self, page: &DraftFilePage) {
        let Some(jump) = self.source_navigation.jump.take() else {
            return;
        };
        let Some(row) = page
            .rows
            .iter()
            .find(|row| row.path == jump.path && jump.hash.as_ref().is_none_or(|h| *h == row.hash))
            .cloned()
        else {
            self.source_navigation.message="The exact target was absent or changed in this bounded project-file review. No other file was opened.".into();
            return;
        };
        if !source_file_eligible(&row) {
            self.source_navigation.message="The exact target exceeds the local source reader limit (12,000 bytes, JS/TS only). No file was opened.".into();
            return;
        }
        self.begin_source_file(row, jump.line, jump.column, jump.back);
    }
    pub(super) fn source_navigation_failed(&mut self) {
        self.source_navigation.result = None;
        self.source_navigation.jump = None;
        self.source_navigation.message =
            "Local source read was unavailable or its owner changed. Review project files again."
                .into();
        self.status = self.source_navigation.message.clone();
    }
    pub(super) fn source_navigation_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if !self.source_navigation.message.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.source.status")
                    .role(Role::Status)
                    .aria_label(self.source_navigation.message.clone())
                    .child(self.source_navigation.message.clone()),
            );
        }
        let Some(page) = &self.source_navigation.page else {
            return panel;
        };
        let blocked = busy || !self.source_navigation_ready();
        panel = panel.child(
            div()
                .id("ordinary.source.heading")
                .role(Role::Heading)
                .child(format!("Local source: {}", page.file.path)),
        );
        if let (Some(line), Some(column)) =
            (&self.source_navigation.line, &self.source_navigation.column)
        {
            panel = panel
                .child(
                    Input::new(line)
                        .aria_label("Source line (one-based)")
                        .disabled(blocked),
                )
                .child(
                    Input::new(column)
                        .aria_label("Source column (one-based UTF-16)")
                        .disabled(blocked),
                );
        }
        for (id, label, operation) in [
            (
                "ordinary.source.definition",
                "Find definition",
                OrdinaryCodeSourceNavigateParamsOperation::V0,
            ),
            (
                "ordinary.source.references",
                "Find references",
                OrdinaryCodeSourceNavigateParamsOperation::V1,
            ),
            (
                "ordinary.source.implementation",
                "Find implementation",
                OrdinaryCodeSourceNavigateParamsOperation::V2,
            ),
            (
                "ordinary.source.hover",
                "Inspect symbol",
                OrdinaryCodeSourceNavigateParamsOperation::V3,
            ),
        ] {
            panel = panel.child(Button::new(id).label(label).disabled(blocked).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.query_source(operation.clone(), window, cx);
                    cx.notify();
                }),
            ));
        }
        if let Some(previous) = self.source_navigation.back.last() {
            let previous = previous.clone();
            panel = panel.child(
                Button::new("ordinary.source.back")
                    .label(format!(
                        "Back to {}:{}:{}",
                        previous.file.path, previous.line, previous.column
                    ))
                    .disabled(blocked)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.jump_source(
                            previous.file.path.clone(),
                            previous.line,
                            previous.column,
                            Some(previous.file.hash.clone()),
                            true,
                            window,
                            cx,
                        );
                        cx.notify();
                    })),
            );
        }
        panel = panel.child(
            Button::new("ordinary.source.close")
                .label("Close local source viewer")
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.source_navigation = Default::default();
                    cx.notify();
                })),
        );
        if let Some(result) = &self.source_navigation.result {
            if let OrdinaryCodeData::Inline(rows) = &result.items {
                if rows.is_empty() && result.hover.is_none() {
                    panel = panel.child(
                        div().child("No matches in this bounded original workspace snapshot."),
                    );
                }
                for (index, row) in rows.iter().take(100).enumerate() {
                    let path = row.path.clone();
                    let (line, column) = (row.line, row.column);
                    panel = panel.child(
                        Button::new(SharedString::from(format!(
                            "ordinary.source.result.{index}"
                        )))
                        .label(format!("Open {}:{}:{}", row.path, line, column))
                        .disabled(blocked)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.jump_source(
                                    path.clone(),
                                    line,
                                    column,
                                    None,
                                    false,
                                    window,
                                    cx,
                                );
                                cx.notify();
                            },
                        )),
                    );
                }
            } else {
                panel =
                    panel.child(div().child("The result list exceeds the inline display bound."));
            }
            if let Some(hover) = &result.hover {
                panel = panel
                    .child(div().child(format!("{}:{}:{}", hover.path, hover.line, hover.column)));
                for text in [&hover.display, &hover.documentation] {
                    if let OrdinaryCodeData::Inline(text) = text {
                        for chunk in accessible_message_chunks(text) {
                            panel = panel.child(div().child(chunk));
                        }
                    }
                }
            }
        }
        let lines: Vec<_> = page.text.split('\n').collect();
        let (start, end) = source_window(self.source_navigation.start_line, lines.len());
        panel = panel
            .child(div().child(format!(
                "Source lines {}–{} of {}",
                start + 1,
                end,
                lines.len()
            )))
            .child(
                Button::new("ordinary.source.earlier")
                    .label("Earlier source lines")
                    .disabled(busy || start == 0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.source_navigation.start_line =
                            this.source_navigation.start_line.saturating_sub(40);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("ordinary.source.later")
                    .label("Later source lines")
                    .disabled(busy || end == lines.len())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.source_navigation.start_line =
                            this.source_navigation.start_line.saturating_add(40);
                        cx.notify();
                    })),
            );
        let mut body = div()
            .id("ordinary.source.body")
            .role(Role::Group)
            .aria_label(format!(
                "Read-only original {} at line {} column {}",
                page.file.path, page.line, page.column
            ))
            .max_h(px(280.))
            .overflow_y_scroll();
        for (index, line) in lines.iter().enumerate().take(end).skip(start) {
            body = body.child(div().child(format!(
                "{}{}  {}",
                if (index + 1) as u64 == page.line {
                    "› "
                } else {
                    ""
                },
                index + 1,
                line
            )));
        }
        panel.child(body)
    }
}
fn source_window(start: usize, total: usize) -> (usize, usize) {
    let start = start.min(total.saturating_sub(1));
    (start, start.saturating_add(40).min(total))
}
fn source_position(value: &str) -> Option<u64> {
    if value.len() > 6 || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<u64>().ok().filter(|v| *v > 0)
}
pub(super) fn source_file_eligible(row: &DraftFileRow) -> bool {
    row.bytes <= 12000
        && [".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs", ".mts", ".cts"]
            .iter()
            .any(|suffix| row.path.to_ascii_lowercase().ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::{source_position, source_window};
    #[test]
    fn source_positions_and_visible_windows_are_bounded() {
        assert_eq!(source_position("1"), Some(1));
        assert_eq!(source_position("0"), None);
        assert_eq!(source_position("-1"), None);
        assert_eq!(source_position("1000000"), None);
        assert_eq!(source_window(0, 500), (0, 40));
        assert_eq!(source_window(usize::MAX, 500), (499, 500));
        assert_eq!(source_window(0, 0), (0, 0));
    }
}
