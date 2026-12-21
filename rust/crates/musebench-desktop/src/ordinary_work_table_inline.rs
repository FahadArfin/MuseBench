//! The document and slide editors expose each heading and data cell directly.
//! Keep text controls only for the visible page, with a sparse draft across pages.
use super::*;
use std::collections::BTreeMap;

pub(super) struct Editor {
    draft: CellDraft,
    fields: BTreeMap<Cell, Entity<TextareaState>>,
}

fn page_rows(first: Cell, table: &Table) -> impl Iterator<Item = usize> {
    std::iter::once(0).chain(first.row..(first.row + ROWS).min(table.height()))
}

impl Editor {
    fn capture(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Result<(), String> {
        let mut page = BTreeMap::new();
        for (&cell, field) in &self.fields {
            if field.update(cx, |state, cx| state.marked_text_range(window, cx).is_some()) {
                return Err(format!("Finish typing in {} before continuing.", cell.address()));
            }
            let text = field.read(cx).value();
            if text.len() > 40_000 {
                return Err(format!("Shorten the text in {} to 10,000 characters.", cell.address()));
            }
            page.insert(cell, text.to_string());
        }
        self.draft.stage(&page)
    }
}

impl Grid {
    pub(super) fn edit_inline(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let target = match command {
            Command::EditInline if self.inline.is_none() => {
                self.inline = Some(Editor {
                    draft: CellDraft::new(&self.source),
                    fields: BTreeMap::new(),
                });
                self.extend = false;
                self.cursor
            }
            Command::ReviseInline if self.inline.is_some() => {
                let Some(&cell) = self.pending.as_ref().and_then(Edit::review_cells)
                    .and_then(|cells| cells.get(self.fill_position)) else { return };
                self.pending = None;
                self.reveal(cell);
                cell
            }
            Command::Jump | Command::InlineTarget(_) => {
                let Some(editor) = &mut self.inline else { return };
                let destination = if let Command::InlineTarget(cell) = command {
                    if self.source.field(cell).is_none() { return; }
                    cell
                } else {
                    if self.address.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) {
                        return;
                    }
                    let address = self.address.read(cx).value().to_string();
                    let Some(cell) = editor.draft.destination(&address) else {
                        self.message = Some(format!("Enter one cell within {}.", self.source.all().address()));
                        return;
                    };
                    cell
                };
                // Keep native undo, selection and IME state intact for local moves.
                if let Some(field) = editor.fields.get(&destination) {
                    field.update(cx, |state, cx| state.focus(window, cx));
                    return;
                }
                let origin = Self::page_origin(destination);
                if origin == self.origin {
                    self.message = Some(format!("{} is read only.", destination.address()));
                    return;
                }
                if let Err(message) = editor.capture(window, cx) {
                    self.message = Some(message);
                    return;
                }
                self.origin = origin;
                destination
            }
            Command::ReviewInline | Command::Seek(_) => {
                let Some(editor) = &mut self.inline else { return };
                if let Err(message) = editor.capture(window, cx) {
                    self.message = Some(message);
                    return;
                }
                if let Command::Seek(first) = command {
                    if first.row == 0 || first.row >= self.source.height().max(2)
                        || first.column >= self.source.width() {
                        return;
                    }
                    self.origin = first;
                    first
                } else {
                    match editor.draft.preview() {
                        Ok(edit) => {
                            let first = edit.review_cells().and_then(|cells| cells.first())
                                .copied().unwrap_or(edit.selection().start);
                            editor.fields.clear();
                            self.pending = Some(edit);
                            self.fill_position = 0;
                            self.reveal(first);
                            self.focus.focus(window, cx);
                        }
                        Err(message) => self.message = Some(message.to_owned()),
                    }
                    return;
                }
            }
            _ => return,
        };
        let Some(editor) = &mut self.inline else { return };
        editor.fields.clear();
        for row in page_rows(self.origin, &self.source) {
            for column in self.origin.column..(self.origin.column + COLUMNS).min(self.source.width()) {
                let cell = Cell { row, column };
                let text = editor.draft.text(cell);
                let field = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 5));
                field.update(cx, |state, cx| state.set_value(text.clone(), window, cx));
                // A control that normalizes its input must never silently
                // replace saved text when the user changes another field.
                if field.read(cx).value().as_ref() == text.as_str() {
                    editor.fields.insert(cell, field);
                }
            }
        }
        if matches!(command, Command::Jump | Command::InlineTarget(_)) && !editor.fields.contains_key(&target) {
            self.message = Some(format!("{} is read only.", target.address()));
            self.address.update(cx, |state, cx| state.focus(window, cx));
            return;
        }
        if let Some(field) = editor.fields.get(&target).or_else(|| editor.fields.values().next()) {
            field.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    pub(super) fn inline_editor(
        &self,
        editor: &Editor,
        busy: bool,
        fenced: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let blocked = busy || fenced;
        let table = &self.source;
        let first = self.origin;
        let end = (first.column + COLUMNS).min(table.width());
        let lower = Cell { row: first.row.min(table.height() - 1), column: first.column };
        let upper = Cell { row: (first.row + ROWS).min(table.height()) - 1, column: end - 1 };
        let visible = Selection::between(lower, upper).address();
        let mut panel = div().flex().flex_col().gap_2().min_w_0()
            .child(div().text_lg().child("Edit cells inline"))
            .child(div().text_sm().child(
                "Row 1 holds headings. Edit source text, including formulas. Tab and Shift+Tab move across pages. Esc returns to the address field without discarding edits."
            ))
            .child(div().flex().items_center().flex_wrap().gap_2()
                .child(div().w(px(150.)).child(Input::new(&self.address)
                    .aria_label("Go to one cell in this draft").disabled(blocked)))
                .child(self.button("work.table.inline-jump", "Go to cell", Command::Jump, blocked, cx))
                .child(format!("Showing {visible} · Table {}", table.all().address())))
            .child(div().flex().flex_wrap().gap_2()
                .child(self.button("work.table.inline-review", "Review changes", Command::ReviewInline, blocked, cx))
                .child(self.button("work.table.inline-cancel", "Discard cell edits", Command::Discard, busy, cx)));
        if let Some(message) = &self.message {
            panel = panel.child(div().id("work.table.inline-message").role(Role::Status)
                .aria_label(message.clone()).child(message.clone()));
        }
        let mut grid = div().id("work.table.inline-grid").role(Role::Table)
            .aria_label("Editable table cells").flex().flex_col().gap_1().min_w_0();
        for row in page_rows(first, table) {
            let mut line = div().id(("work.table.inline-row", row)).role(Role::Row)
                .flex().gap_1().min_w_0();
            for column in first.column..end {
                let cell = Cell { row, column };
                let address = cell.address();
                let label = if row == 0 { format!("Heading {address}") } else { format!("Cell {address}") };
                let mut slot = div().id(("work.table.inline-cell", row * table.width() + column))
                    .role(if row == 0 { Role::ColumnHeader } else { Role::Cell })
                    .aria_label(label.clone()).flex_1().min_w_0().flex().flex_col()
                    .child(div().text_sm().child(address));
                if let Some(field) = editor.fields.get(&cell) {
                    let input = field.clone();
                    let revision = self.revision;
                    let block = table.id().to_owned();
                    slot = slot.child(Textarea::new(field).aria_label(label).disabled(blocked))
                        .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                            let key = &event.keystroke;
                            let mods = &key.modifiers;
                            if blocked || event.prefer_character_input || mods.alt || mods.control || mods.platform
                                || !matches!(key.key.as_str(), "tab" | "escape")
                                || crate::ordinary_startup_view::native_composition()
                                || !input.read(cx).focus_handle(cx).is_focused(window)
                                || input.update(cx, |state, cx| state.marked_text_range(window, cx).is_some())
                            { return; }
                            let Some(grid) = view.work.objects.as_ref().and_then(|p| p.table.as_ref()) else { return };
                            let Some(editor) = &grid.inline else { return };
                            if grid.revision != revision || grid.source.id() != block || grid.pending.is_some()
                                || editor.fields.get(&cell) != Some(&input) { return; }
                            if key.key == "escape" {
                                if mods.shift { return; }
                                grid.address.update(cx, |field, cx| {
                                    let value = cell.address();
                                    let end = value.len();
                                    field.set_value(value, window, cx);
                                    field.focus(window, cx);
                                    field.set_selected_range(0..end, cx);
                                });
                            } else {
                                // Skip read-only controls on this page. Leave normal focus traversal
                                // available at the first and last editable cells of the table.
                                let mut next = editor.draft.neighbor(cell, mods.shift);
                                while let Some(to) = next {
                                    let local = (first.column..end).contains(&to.column)
                                        && (to.row == 0 || (first.row..first.row + ROWS).contains(&to.row));
                                    if !local || editor.fields.contains_key(&to) { break; }
                                    next = editor.draft.neighbor(to, mods.shift);
                                }
                                let Some(next) = next else { return };
                                Self::dispatch(view, Command::InlineTarget(next), revision, &block, window, cx);
                            }
                            window.prevent_default();
                            cx.stop_propagation();
                        }));
                } else {
                    let text = editor.draft.text(cell);
                    slot = slot.child(div().id(("work.table.inline-readonly", row * table.width() + column))
                        .role(Role::Group).text_sm().aria_label(text.clone())
                        .child(format!("Read only · {}", text.chars().take(80).collect::<String>())));
                }
                line = line.child(slot);
            }
            grid = grid.child(line);
        }
        panel.child(grid).child(self.page_buttons(table, blocked, cx))
    }

    pub(super) fn inline_review(
        &self,
        edit: &Edit,
        busy: bool,
        fenced: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let panel = div().flex().flex_col().gap_1();
        let Some(cells) = edit.review_cells() else { return panel };
        let index = self.fill_position;
        let Some(&at) = cells.get(index) else { return panel };
        let old = self.source.text(at);
        let new = edit.table().text(at);
        // Always include the first difference, even at the end of long text.
        let common = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
        let offset = if common < 200 { 0 } else { common - 60 };
        let shown = |value: &str| {
            if value.is_empty() { return "Blank".to_owned() }
            let mut chars = value.chars().skip(offset);
            let mut excerpt = chars.by_ref().take(240).collect::<String>();
            if offset > 0 { excerpt.insert(0, '…'); }
            if chars.next().is_some() { excerpt.push('…'); }
            format!("{excerpt:?}")
        };
        let change = format!("Change {} of {} · {}\nBefore  {}\nAfter  {}",
            index + 1, cells.len(), at.address(), shown(&old), shown(&new));
        panel.child(div().id("work.table.inline-change").role(Role::Status)
            .aria_label(change.clone()).child(change))
            .child(div().text_sm().child(format!(
                "Only marked cells will change. The summary and Copy include the full range {}.",
                edit.selection().address(),
            )))
            .child(div().flex().flex_wrap().gap_1()
                .child(self.button("work.table.inline-prev", "Previous change",
                    Command::InspectFill(index.saturating_sub(1)), busy || index == 0, cx))
                .child(self.button("work.table.inline-next", "Next change",
                    Command::InspectFill(index + 1), busy || index + 1 >= cells.len(), cx))
                .children(self.inline.as_ref().map(|_| self.button(
                    "work.table.inline-revise", "Continue editing", Command::ReviseInline, busy || fenced, cx))))
    }
}
