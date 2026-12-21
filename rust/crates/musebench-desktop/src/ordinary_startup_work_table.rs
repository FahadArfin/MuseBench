//! Paginated table editor shared by document blocks and unlocked slide tables.
//! Project only visible cells. Keep preview edits separate from the saved data.
use super::*;
use gpui_kit::component::{Selectable, input::{Textarea, TextareaState}};
use musebench_core::work::creative_edit::controls::document::fields::table::{
    Cell, CellDraft, Direction as GridDirection, Edit, Format, FormulaFill, Operation, Selection, Table,
    formula::{Function, Preview as Calculation}, workbook::Sheets,
};

#[path = "ordinary_work_table_fill.rs"]
mod fill;
#[path = "ordinary_work_table_inline.rs"]
mod inline;
#[path = "ordinary_work_table_search.rs"]
mod search;

const ROWS: usize = 7;
const COLUMNS: usize = 4;
const RELATED_PAGE_SIZE: usize = 3;

pub(super) struct Grid {
    item: String,
    revision: u64,
    source: Table,
    sheets: Option<Sheets>,
    selection: Selection,
    // Keep the moving end independent of the normalized range. A Shift
    // selection can cross the anchor and continue on the opposite page.
    anchor: Cell,
    cursor: Cell,
    focus: FocusHandle,
    summary: String,
    address: Entity<InputState>,
    _jump: Subscription,
    search: Option<search::Search>,
    origin: Cell,
    extend: bool,
    structure: bool,
    track_references: bool,
    calculation: Option<Calculation>,
    formula_input: Option<Entity<TextareaState>>,
    inline: Option<inline::Editor>,
    pending: Option<Edit>,
    fill_position: usize,
    related_page: usize,
    fill_empty_only: bool,
    saving: bool,
    message: Option<String>,
}

pub(super) fn open_button(block: &str, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Button {
    let block = block.to_owned();
    Button::new("work.table.open")
        .label("Edit table grid")
        .on_activate(
            busy,
            cx.listener(move |view, _, window, cx| {
                let work = &mut view.work;
                if work.busy || work.fenced || work.has_unsaved() {
                    return;
                }
                let Some((item, revision, doc)) = &work.selected else {
                    return;
                };
                let Some(source) = Table::read(&doc.controls, &block) else {
                    return;
                };
                let Some(panel) = &mut work.objects else { return };
                if panel.selected_block() != Some(block.as_str()) {
                    return;
                }
                let address = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder("A1 or A2:D8")
                        .validate(|s, _| s.len() <= 32)
                });
                let jump = cx.subscribe_in(&address, window, |view, field, event, window, cx| {
                    if !matches!(event, InputEvent::PressEnter { secondary: false, shift: false }) {
                        return;
                    }
                    let Some(grid) = view.work.objects.as_ref().and_then(|panel| panel.table.as_ref()) else {
                        return;
                    };
                    if field != &grid.address || !field.read(cx).focus_handle(cx).is_focused(window) {
                        return;
                    }
                    let revision = grid.revision;
                    let block = grid.source.id().to_owned();
                    Grid::dispatch(view, Command::Jump, revision, &block, window, cx);
                });
                let selection = Selection::default();
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                panel.table = Some(Grid {
                    item: item.clone(),
                    revision: *revision,
                    summary: source.summary(selection),
                    sheets: doc.controls.document.as_ref().and_then(|d| d.sheets.clone())
                        .filter(|s| s.contains(&source)),
                    source,
                    selection,
                    anchor: selection.start,
                    cursor: selection.start,
                    focus,
                    address,
                    _jump: jump,
                    search: None,
                    origin: Cell { row: 1, column: 0 },
                    extend: false,
                    structure: false,
                    track_references: false,
                    calculation: None,
                    formula_input: None,
                    inline: None,
                    pending: None,
                    fill_position: 0,
                    related_page: 0,
                    fill_empty_only: false,
                    saving: false,
                    message: None,
                });
                work.notice = None;
                cx.notify();
            }),
        )
}

impl Panel {
    pub(in super::super) fn editing_table(&self, block: &str) -> bool {
        self.table
            .as_ref()
            .is_some_and(|g| g.source.id() == block && !g.reviewing() && !g.saving)
    }

    pub(in super::super) fn refresh_table(&mut self, doc: Option<&WorkDocumentRead>, revision: u64) {
        let Some(grid) = &mut self.table else { return };
        let Some(source) = doc.and_then(|doc| Table::read(&doc.controls, grid.source.id())) else {
            self.reset_selection();
            return;
        };
        // An inline draft can span widely separated cells. After saving, keep
        // the review cursor on a single edited cell so a follow-up edit cannot
        // accidentally replace the intervening rows and columns.
        grid.related_page = 0;
        let selection = grid.pending.take().map_or(grid.selection, |edit| {
            if edit.operation() == Operation::EditCells {
                if let Some(&at) = edit.review_cells().and_then(|cells| cells.get(grid.fill_position)) {
                    return Selection::between(at, at);
                }
            }
            edit.selection()
        });
        let selection = if source.all().includes(selection.end) {
            selection
        } else {
            Selection::default()
        };
        grid.sheets = doc.and_then(|d| d.controls.document.as_ref()).and_then(|d| d.sheets.clone())
            .filter(|s| s.contains(&source));
        grid.source = source;
        grid.search = None;
        if grid.calculation.is_some() {
            grid.calculation = Some(Calculation::with_sheets(&grid.source, grid.sheets.as_ref()));
        }
        grid.formula_input = None;
        grid.inline = None;
        grid.revision = revision;
        grid.message = None;
        grid.saving = false;
        grid.select(selection);
    }

    pub(in super::super) fn table_failed(&mut self) {
        if let Some(grid) = &mut self.table {
            grid.saving = false;
            grid.message = Some("Save failed. The preview is still available to copy.".into());
        }
    }

    pub(in super::super) fn table_panel(
        &self,
        busy: bool,
        fenced: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Div> {
        Some(self.table.as_ref()?.render(busy, fenced, cx))
    }
}

#[derive(Clone, Copy)]
enum Command {
    Select(Cell),
    ExtendTo(Cell),
    Collapse,
    Seek(Cell),
    Jump,
    GoTo,
    Find,
    FindNext(bool),
    CloseFind,
    ToggleFindCase,
    Replace(Selection),
    Extend,
    All,
    Rows,
    Columns,
    Copy(Format),
    CopyValues(Format),
    Calculate,
    NextError,
    WriteFormula,
    ReviewFormula,
    ReviseFormula,
    Preview(Operation),
    ToggleEmptyFill,
    ToggleReferences,
    InspectFill(usize),
    RelatedPage(usize),
    NextReplacement,
    NextFillError,
    Structure,
    EditCell,
    EditInline,
    InlineTarget(Cell),
    ReviewInline,
    ReviseInline,
    Apply,
    Discard,
    Close,
}

impl Grid {
    pub(super) fn reviewing(&self) -> bool {
        (self.pending.is_some() || self.formula_input.is_some() || self.inline.is_some()) && !self.saving
    }

    fn shown(&self) -> (&Table, Selection) {
        match &self.pending {
            Some(edit) => (edit.table(), edit.selection()),
            None => (&self.source, self.selection),
        }
    }

    fn shown_sheets(&self) -> Option<&Sheets> {
        self.pending.as_ref().and_then(Edit::preview_sheets).or(self.sheets.as_ref())
    }

    fn update_summary(&mut self) {
        if self.calculation.as_ref().is_some_and(|calc| !calc.is_for(self.shown().0)) {
            self.calculation = Some(Calculation::with_sheets(self.shown().0, self.shown_sheets()));
        }
        let (table, selection) = self.shown();
        self.summary = match &self.calculation {
            Some(calc) => calc.summary(selection),
            None => table.summary(selection),
        };
    }

    fn page_origin(first: Cell) -> Cell {
        Cell {
            row: first.row.saturating_sub(1) / ROWS * ROWS + 1,
            column: first.column / COLUMNS * COLUMNS,
        }
    }

    fn reveal(&mut self, first: Cell) {
        self.update_summary();
        self.origin = Self::page_origin(first);
        self.extend = false;
    }

    fn select(&mut self, selection: Selection) {
        self.selection = selection;
        self.anchor = selection.end;
        self.cursor = selection.start;
        self.reveal(self.cursor);
    }

    fn shortcut(&self, event: &KeyDownEvent) -> Option<Command> {
        use Command::*;
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if event.prefer_character_input || mods.alt || mods.platform {
            return None;
        }
        if !event.is_held && mods.control && !mods.shift && key == "c" {
            return Some(Copy(Format::Tsv));
        }
        if !event.is_held && mods.control && mods.shift && key == "c" && self.calculation.is_some() {
            return Some(CopyValues(Format::Tsv));
        }
        if self.pending.is_some() {
            if !mods.control && !mods.shift {
                if let Some(changes) = self.pending.as_ref().and_then(Edit::review_cells) {
                    let last = changes.len().saturating_sub(1);
                    match key {
                        "left" | "up" => return Some(InspectFill(self.fill_position.saturating_sub(1))),
                        "right" | "down" => return Some(InspectFill((self.fill_position + 1).min(last))),
                        "home" => return Some(InspectFill(0)),
                        "end" => return Some(InspectFill(last)),
                        _ => {}
                    }
                }
            }
            return (!event.is_held && !mods.control && !mods.shift && key == "escape")
                .then(|| escape_preview_command(self.inline.is_some(), self.formula_input.is_some()));
        }
        if !event.is_held && mods.control && !mods.shift && key == "f" {
            return Some(Find);
        }
        if !event.is_held && mods.control && mods.shift && self.calculation.is_some() {
            match key {
                "d" => return Some(Preview(Operation::FillFormula(FormulaFill::Down))),
                "r" => return Some(Preview(Operation::FillFormula(FormulaFill::Right))),
                _ => {}
            }
        }
        let mut cell = self.cursor;
        let last = self.source.all().end;
        match key {
            "up" if mods.control => cell = self.source.data_edge(cell, GridDirection::Up)?,
            "down" if mods.control => cell = self.source.data_edge(cell, GridDirection::Down)?,
            "left" if mods.control => cell = self.source.data_edge(cell, GridDirection::Left)?,
            "right" if mods.control => cell = self.source.data_edge(cell, GridDirection::Right)?,
            "up" => cell.row = cell.row.saturating_sub(1),
            "down" => cell.row = (cell.row + 1).min(last.row),
            "left" => cell.column = cell.column.saturating_sub(1),
            "right" => cell.column = (cell.column + 1).min(last.column),
            "space" if !event.is_held && mods.control && !mods.shift => return Some(Columns),
            "space" if !event.is_held && !mods.control && mods.shift => return Some(Rows),
            "home" => cell = if mods.control { Cell::default() } else { Cell { column: 0, ..cell } },
            "end" => cell = if mods.control { last } else { Cell { column: last.column, ..cell } },
            "pageup" if !mods.control => cell.row = cell.row.saturating_sub(ROWS),
            "pagedown" if !mods.control => cell.row = (cell.row + ROWS).min(last.row),
            _ if event.is_held || mods.shift => return None,
            _ if mods.control => {
                return Some(match key {
                    "a" => All,
                    "g" => GoTo,
                    "v" => Preview(Operation::Paste(Format::Tsv)),
                    "d" => Preview(Operation::FillDown),
                    "r" => Preview(Operation::FillRight),
                    _ => return None,
                });
            }
            "enter" | "f2" if self.selection.start == self.selection.end => return Some(EditCell),
            "escape" => return Some(Collapse),
            "delete" | "backspace" => return Some(Preview(Operation::Clear)),
            _ => return None,
        }
        Some(if mods.shift { ExtendTo(cell) } else { Select(cell) })
    }

    fn dispatch(
        view: &mut OrdinaryStartupView,
        command: Command,
        revision: u64,
        block: &str,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let work = &mut view.work;
        if work.busy || work.edit.is_some() {
            return;
        }
        let Some((item, current, doc)) = work.selected.as_ref() else {
            return;
        };
        let Some(panel) = &mut work.objects else { return };
        let Some(grid) = &mut panel.table else { return };
        if *current != revision
            || grid.revision != revision
            || *item != grid.item
            || block != grid.source.id()
            || grid.saving
        {
            return;
        }
        use Command::*;
        let inspecting = matches!(command, RelatedPage(_) | InspectFill(_) | NextReplacement | NextFillError);
        if work.fenced && !inspecting && !matches!(command, Copy(_) | CopyValues(_) | Calculate | Seek(_) | Discard | Close | CloseFind) {
            return;
        }
        if grid.pending.is_some() && !inspecting && !matches!(command, Copy(_) | CopyValues(_) | Calculate | Seek(_) | Apply | Discard | ReviseFormula | ReviseInline) {
            return;
        }
        if grid.formula_input.is_some() && grid.pending.is_none() && !matches!(command, ReviewFormula | Discard) {
            return;
        }
        if grid.inline.is_some() && grid.pending.is_none() && !matches!(command, ReviewInline | Seek(_) | InlineTarget(_) | Jump | Discard) {
            return;
        }
        if !matches!(command, Find | FindNext(_) | Replace(_) | CloseFind | ToggleFindCase | Close | EditCell | EditInline | InlineTarget(_) | ReviewInline | ReviseInline | Structure | Seek(_) | Jump | GoTo | WriteFormula | ReviewFormula | ReviseFormula) {
            grid.focus.focus(window, cx);
        }
        grid.message = None;
        match command {
            Close => panel.table = None,
            Find => grid.open_search(window, cx),
            FindNext(previous) => grid.find_cells(previous, window, cx),
            ToggleFindCase => grid.toggle_search_case(),
            CloseFind => {
                if !window.is_visible() || !window.is_window_active() || crate::ordinary_startup_view::native_composition()
                    || grid.search.as_ref().is_some_and(|search| search.composing(window, cx)) { return; }
                let focus_back = grid.search.as_ref().is_some_and(|search| search.owns_focus(window, cx));
                grid.search = None;
                if focus_back && window.is_visible() && window.is_window_active()
                    && !crate::ordinary_startup_view::native_composition() { grid.focus.focus(window, cx); }
            },
            Replace(selection) => grid.replace_cells(selection, window, cx),
            Calculate => {
                grid.calculation = grid.calculation.is_none().then(||
                    Calculation::with_sheets(grid.shown().0, grid.shown_sheets()));
                grid.update_summary();
            }
            NextError => {
                if let Some(cell) = grid.calculation.as_ref().and_then(|calc| calc.next_error(grid.cursor)) {
                    grid.select(Selection::between(cell, cell));
                }
            }
            WriteFormula => {
                if grid.calculation.is_none() || !grid.source.allows(grid.selection, Operation::Formula) {
                    return;
                }
                let source = grid.source.text(grid.selection.start);
                let value = if source.starts_with('=') { source } else { "=".to_owned() };
                let field = cx.new(|cx| TextareaState::new(window, cx)
                    .auto_grow(2, 8).placeholder("=SUM(B2:B8)"));
                field.update(cx, |text, cx| text.set_value(value.clone(), window, cx));
                if field.read(cx).value().as_ref() == value.as_str() {
                    field.update(cx, |text, cx| {
                        text.focus(window, cx);
                        text.set_selected_range(value.len()..value.len(), cx);
                    });
                    grid.formula_input = Some(field);
                } else {
                    grid.message = Some("The original text cannot be displayed unchanged. Use Edit cell.".into());
                }
            }
            ReviewFormula => {
                let Some(input) = &grid.formula_input else { return };
                if input.update(cx, |text, cx| text.marked_text_range(window, cx).is_some()) {
                    return;
                }
                let value = input.read(cx).value();
                match grid.source.preview(grid.selection, Operation::Formula, value.as_ref()) {
                    Ok(edit) => {
                        let first = edit.selection().start;
                        grid.pending = Some(edit);
                        grid.reveal(first);
                        grid.focus.focus(window, cx);
                    }
                    Err(problem) => grid.message = Some(problem.to_owned()),
                }
            }
            ReviseFormula => {
                if grid.formula_input.is_none() { return; }
                grid.pending = None;
                if grid.calculation.is_none() {
                    grid.calculation = Some(Calculation::with_sheets(&grid.source, grid.sheets.as_ref()));
                }
                grid.reveal(grid.cursor);
                if let Some(field) = &grid.formula_input {
                    field.update(cx, |text, cx| text.focus(window, cx));
                }
            }
            Structure => grid.structure = !grid.structure,
            EditInline | ReviewInline | ReviseInline | InlineTarget(_) => grid.edit_inline(command, window, cx),
            Jump if grid.inline.is_some() => grid.edit_inline(command, window, cx),
            Seek(_) if grid.inline.is_some() && grid.pending.is_none() => grid.edit_inline(command, window, cx),
            Seek(cell) => grid.origin = cell,
            Extend => grid.extend = !grid.extend,
            Select(cell) | ExtendTo(cell) => {
                if !grid.source.all().includes(cell) {
                    return;
                }
                if grid.extend {
                    grid.anchor = grid.selection.start;
                } else if matches!(command, Select(_)) {
                    grid.anchor = cell;
                }
                grid.cursor = cell;
                grid.selection = Selection::between(grid.anchor, cell);
                grid.reveal(cell);
            }
            Collapse => grid.select(Selection::between(grid.cursor, grid.cursor)),
            All => grid.select(grid.source.all()),
            Rows => {
                let mut selected = grid.selection;
                selected.start.column = 0;
                selected.end.column = grid.source.width() - 1;
                grid.select(selected);
            }
            Columns => {
                let mut selected = grid.selection;
                selected.start.row = 0;
                selected.end.row = grid.source.height() - 1;
                grid.select(selected);
            }
            GoTo => {
                let address = grid.selection.address();
                let len = address.len();
                grid.address.update(cx, |input, cx| {
                    input.set_value(address, window, cx);
                    input.focus(window, cx);
                    input.set_selected_range(0..len, cx);
                });
            }
            Jump => {
                if grid
                    .address
                    .update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
                {
                    return;
                }
                let address = grid.address.read(cx).value().to_string();
                if let Some(selection) = grid.source.select(&address) {
                    grid.select(selection);
                    grid.focus.focus(window, cx);
                } else {
                    grid.message = Some(format!(
                        "Choose a cell or range within {}.",
                        grid.source.all().address()
                    ));
                }
            }
            Copy(format) => {
                let (table, range) = grid.shown();
                if let Some(text) = table.copy(range, format) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    grid.message = Some(format!(
                        "Copied {}. Formula-like text is prefixed with an apostrophe.",
                        range.address()
                    ));
                }
            }
            CopyValues(format) => {
                let (_, range) = grid.shown();
                if let Some(text) = grid.calculation.as_ref().and_then(|calc| calc.copy_values(range, format)) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    grid.message = Some(format!(
                        "Copied values from {}. Formula errors are copied as text.", range.address()
                    ));
                }
            }
            EditCell => {
                if grid.selection.start != grid.selection.end {
                    return;
                }
                let Some(offset) = grid.source.field(grid.selection.start) else {
                    return;
                };
                work.edit_document_field(block, offset, window, cx);
            }
            ToggleReferences => grid.track_references = !grid.track_references,
            ToggleEmptyFill => grid.fill_empty_only = !grid.fill_empty_only,
            RelatedPage(page) => {
                let Some(edit) = &grid.pending else { return };
                if page >= edit.related_formulas().len().div_ceil(RELATED_PAGE_SIZE) {
                    return;
                }
                grid.related_page = page;
            }
            InspectFill(_) | NextReplacement | NextFillError => grid.inspect_fill(command),
            Preview(operation) => {
                if matches!(operation, Operation::FillFormula(_)) && grid.calculation.is_none() { return; }
                let text = if operation.uses_clipboard() {
                    cx.read_from_clipboard()
                        .and_then(|c| c.text())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let preview = match operation {
                    Operation::FillFormula(direction) => grid.source.preview_workbook_fill(
                        grid.selection, direction, grid.fill_empty_only, grid.sheets.as_ref(),
                    ),
                    _ if grid.track_references && operation.tracks_references() =>
                        grid.source.preview_workbook_tracking(
                            grid.selection, operation, grid.sheets.as_ref(),
                        ).map_err(str::to_owned),
                    _ => grid.source.preview(grid.selection, operation, &text).map_err(str::to_owned),
                };
                match preview {
                    Ok(edit) => {
                        grid.fill_position = 0;
                        grid.related_page = 0;
                        let first = edit.review_cells().and_then(|changes| changes.first())
                            .copied().unwrap_or(edit.selection().start);
                        grid.pending = Some(edit);
                        grid.reveal(first);
                    }
                    Err(message) => grid.message = Some(message),
                }
            }
            Discard => {
                grid.pending = None;
                grid.related_page = 0;
                grid.formula_input = None;
                grid.inline = None;
                grid.reveal(grid.cursor);
            }
            Apply => {
                let Some(edit) = grid
                    .pending
                    .as_ref()
                    .filter(|edit| edit.permitted(&doc.controls))
                    .cloned()
                else {
                    return;
                };
                grid.saving = true;
                work.apply_direct(
                    view.saved.inputs.work_package(),
                    DirectEdit::Manage(Action::Table(edit)),
                    "Table saved",
                    cx,
                );
                if !work.busy {
                    if let Some(panel) = &mut work.objects {
                        panel.table_failed();
                    }
                }
            }
        }
        cx.notify();
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        command: Command,
        disabled: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Button {
        let block = self.source.id().to_owned();
        let revision = self.revision;
        Button::new(id).label(label).on_activate(
            disabled,
            cx.listener(move |view, _, window, cx| Self::dispatch(view, command, revision, &block, window, cx)),
        )
    }

    fn page_buttons(&self, table: &Table, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        use Command::Seek;
        let first = self.origin;
        let end_row = (first.row + ROWS).min(table.height());
        let end_column = (first.column + COLUMNS).min(table.width());
        let mut nav = div().flex().items_center().gap_2().flex_wrap();
        if table.height() > ROWS + 1 {
            nav = nav
                .child(self.button(
                    "work.table.prev-rows",
                    "Previous rows",
                    Seek(Cell {
                        row: first.row.saturating_sub(ROWS).max(1),
                        ..first
                    }),
                    busy || first.row <= 1,
                    cx,
                ))
                .child(self.button(
                    "work.table.next-rows",
                    "Next rows",
                    Seek(Cell {
                        row: end_row,
                        ..first
                    }),
                    busy || end_row >= table.height(),
                    cx,
                ));
        }
        if table.width() > COLUMNS {
            nav = nav
                .child(self.button(
                    "work.table.prev-columns",
                    "Previous columns",
                    Seek(Cell {
                        column: first.column.saturating_sub(COLUMNS),
                        ..first
                    }),
                    busy || first.column == 0,
                    cx,
                ))
                .child(self.button(
                    "work.table.next-columns",
                    "Next columns",
                    Seek(Cell {
                        column: end_column,
                        ..first
                    }),
                    busy || end_column >= table.width(),
                    cx,
                ));
        }
        nav
    }

    fn render(&self, busy: bool, fenced: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        use Command::*;
        let (table, selected) = self.shown();
        let blocked = busy || fenced;
        let group = || div().flex().items_center().gap_2().flex_wrap();
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        let data_rows = table.height() - 1;
        let heading = format!(
            "{} columns · {data_rows} data rows · Row 1 contains headings",
            table.width()
        );
        if let Some(editor) = self.inline.as_ref().filter(|_| self.pending.is_none()) {
            return self.inline_editor(editor, busy, fenced, cx);
        }
        if let Some(field) = self.formula_input.as_ref().filter(|_| self.pending.is_none()) {
            let address = selected.start.address();
            let original = table.text(selected.start);
            let mut previous = original.chars().take(180).collect::<String>();
            if previous.len() < original.len() { previous.push('…'); }
            if previous.is_empty() { previous = "Blank".to_owned(); }
            panel = panel
                .child(div().text_lg().child(format!("Formula for {address}")))
                .child(div().text_sm().child(format!("Current cell  {previous}")))
                .child(Textarea::new(field).aria_label(format!("Formula for {address}")).disabled(blocked))
                .child(div().text_sm().child(
                    "Try =ROUND(A2*B2,2), =SUM(B2:B8) or =IF(A2>0,A2*B2,0). Local numeric IF uses IF(condition, number_if_true, number_if_false); zero is false and only the selected branch calculates. Comparisons = <> < <= > >= produce 1 or 0. Numeric functions include ABS, INT, SIGN, SQRT, MOD, ROUND, ROUNDUP and ROUNDDOWN. Row 1 holds headings. Aggregates skip headings, blank cells and text. Use Edit cell for literal text.",
                ));
            if let Some(message) = &self.message {
                panel = panel.child(div().id("work.table.formula-problem")
                    .role(Role::Status).child(message.clone()));
            }
            return panel.child(group()
                .child(self.button("work.table.review-formula", "Preview formula", ReviewFormula, blocked, cx))
                .child(self.button("work.table.cancel-formula", "Discard formula draft", Discard, busy, cx)));
        }
        if let Some(edit) = &self.pending {
            let mut label = format!(
                "Preview · {} · {}",
                if edit.operation() == Operation::EditCells && self.inline.is_none() { "Replace text" } else { edit.operation().label() },
                if edit.operation() == Operation::EditCells { selected.address() } else { self.selection.address() }
            );
            if edit.operation() == Operation::EditCells {
                label.push_str(&format!(" · {} changed", edit.review_cells().map_or(0, |c| c.len())));
            }
            if let Some(changes) = edit.formula_changes() {
                label.push_str(&format!(" · {} changed", changes.cells.len()));
                if self.fill_empty_only {
                    label.push_str(&format!(" · {} occupied cells skipped", changes.skipped));
                } else {
                    label.push_str(&format!(" · {} nonempty cells replaced", changes.replaced));
                }
            }
            if let Some(cells) = edit.adjusted_formulas() {
                label.push_str(&format!(" · {} formulas adjusted on this sheet", cells.len()));
            }
            if self.source.height() > table.height() {
                let count = self.source.height() - table.height();
                let noun = if count == 1 { "row" } else { "rows" };
                label.push_str(&format!(" · {count} {noun} removed"));
            }
            panel = panel
                .child(
                    div()
                        .id("work.table.preview")
                        .role(Role::Heading)
                        .aria_label(label.clone())
                        .child(label),
                );
            let related = edit.related_formulas();
            let save_label = if related.is_empty() {
                "Save table revision"
            } else {
                let pages = related.len().div_ceil(RELATED_PAGE_SIZE);
                let page = self.related_page.min(pages - 1);
                let start = page * RELATED_PAGE_SIZE;
                let end = (start + RELATED_PAGE_SIZE).min(related.len());
                let noun = if related.len() == 1 { "formula" } else { "formulas" };
                panel = panel.child(format!(
                    "Other sheets · {} {noun} will change · Showing {}–{}",
                    related.len(), start + 1, end,
                ));
                if pages > 1 {
                    panel = panel.child(group()
                        .child(self.button(
                            "work.table.related-prev", "Previous changes", RelatedPage(page.saturating_sub(1)),
                            busy || page == 0, cx,
                        ))
                        .child(format!("Page {} of {pages}", page + 1))
                        .child(self.button(
                            "work.table.related-next", "Next changes", RelatedPage(page + 1),
                            busy || page + 1 >= pages, cx,
                        )));
                }
                for change in &related[start..end] {
                    panel = panel.child(div().flex().flex_col().text_sm()
                        .child(format!("{} · {}", change.sheet, change.cell.address()))
                        .child(format!("Before · {}", change.before))
                        .child(format!("After · {}", change.after)));
                }
                "Save changes across sheets"
            };
            panel = panel.child(
                    group()
                        .child(self.button("work.table.apply", save_label, Apply, blocked, cx))
                        .child(self.button("work.table.discard", discard_preview_label(self.inline.is_some(), self.formula_input.is_some()), Discard, busy, cx)),
                );
            if !blocked && (self.inline.is_some() || self.formula_input.is_some()) {
                panel = panel.child(div().text_sm().child("Press Escape to continue editing without discarding the draft."));
            }
            if edit.operation() == Operation::EditCells {
                panel = panel.child(self.inline_review(edit, busy, fenced, cx));
            } else if edit.formula_changes().is_some() {
                panel = panel.child(self.fill_review(edit, busy, cx));
            } else if let Some(cells) = edit.adjusted_formulas() {
                let pos = self.fill_position;
                if let Some(&at) = cells.get(pos) {
                    panel = panel.child(group()
                        .child(self.button("work.table.prior-reference", "Previous formula", InspectFill(pos.saturating_sub(1)), busy || pos == 0, cx))
                        .child(self.button("work.table.next-reference", "Next formula", InspectFill(pos + 1), busy || pos + 1 >= cells.len(), cx)))
                        .child(format!("{} of {} · {} · {}", pos + 1, cells.len(), at.address(), table.text(at)));
                }
            }
            if self.formula_input.is_some() {
                panel = panel.child(group().child(self.button(
                    "work.table.revise-formula", "Revise formula", ReviseFormula, blocked, cx,
                )));
            }
        } else {
            panel = panel.child(
                group()
                    .child(self.button("work.table.close", "Back to fields", Close, busy, cx))
                    .child(self.button("work.table.edit-inline", "Edit cells inline", EditInline, blocked, cx))
                    .child(self.button(
                        "work.table.edit",
                        "Edit cell",
                        EditCell,
                        blocked || selected.start != selected.end,
                        cx,
                    ))
                    .child(
                        self.button(
                            "work.table.extend",
                            if self.extend {
                                "Cancel extension"
                            } else {
                                "Extend selection"
                            },
                            Extend,
                            blocked,
                            cx,
                        )
                        .selected(self.extend),
                    )
                    .child(self.button("work.table.select-all", "Select all", All, blocked, cx))
                    .child(self.button("work.table.select-rows", "Select rows", Rows, blocked, cx))
                    .child(self.button(
                        "work.table.select-columns",
                        "Select columns",
                        Columns,
                        blocked,
                        cx,
                    )),
            );
            panel = panel.child(
                group()
                    .child(
                        div().w(px(162.)).child(
                            Input::new(&self.address)
                                .aria_label("Cell, range, whole rows or whole columns")
                                .disabled(blocked),
                        ),
                    )
                    .child(self.button("work.table.jump", "Select range", Jump, blocked, cx))
                    .child(heading.clone()),
            );
        }
        if self.pending.is_some() {
            panel = panel.child(heading);
        }
        let active_calculation = self.calculation.is_some();
        let mut formulas = group().child(
            self.button(
                "work.table.calculate",
                if active_calculation { "Show source text" } else { "Calculate formulas" },
                Calculate, busy, cx,
            ).selected(active_calculation),
        );
        if let Some(calc) = &self.calculation {
            let (count, errors) = calc.counts();
            let noun = if count == 1 { "formula" } else { "formulas" };
            let issue = if errors == 1 { "error" } else { "errors" };
            formulas = formulas.child(format!("Local preview · {count} {noun} · {errors} {issue}"));
            if self.pending.is_none() {
                formulas = formulas.child(self.button(
                    "work.table.write-formula", "Write formula", WriteFormula,
                    blocked || !table.allows(selected, Operation::Formula), cx,
                ));
            }
            if errors > 0 && self.pending.is_none() {
                formulas = formulas.child(self.button(
                    "work.table.next-error", "Next formula error", NextError, blocked, cx,
                ));
            }
            panel = panel.child(formulas).child(div().text_sm().child(
                "Try =A2*B2, =SUM(C2:C8), =COUNTBLANK(A2:A8) or =IF(A2>0,A2*B2,0). Use + - * / ^ and parentheses; a trailing % divides by 100. Numeric functions include SUM, AVERAGE, COUNT, MIN, MAX, PRODUCT, ABS, INT, SIGN, SQRT, MOD, QUOTIENT, ROUND and ROUNDDOWN. TRUNC, EVEN and ODD are also available in the reviewed edited-Excel formula export when its safety checks pass.",
            ));
            panel = panel.child(div().text_sm().child(
                "Local preview also supports IF, IFERROR, ISNUMBER, COUNTBLANK, POWER, ROUNDUP, EXP, LN, LOG10, SUMSQ, MEDIAN, GEOMEAN, VAR.S, VAR.P, STDEV.S, STDEV.P, SUMPRODUCT, LARGE, SMALL, COUNTIF, SUMIF, AVERAGEIF, COUNTIFS, SUMIFS and AVERAGEIFS. COUNTBLANK counts empty cells, not whitespace or zero; formula-generated text is unsupported. GEOMEAN requires positive numbers. Conditional functions accept numeric equality or quoted numeric comparisons such as \">=5\"."
            ));
            panel = panel.child(div().text_sm().child(
                "Use =INDEX(A2:B8,2,1), =MATCH(5,A2:A8,0), =VLOOKUP(5,A2:B8,2,0) or =HLOOKUP(5,A2:H3,2,0). =XLOOKUP(5,A2:A8,B2:B8,0,0,-1) searches exact numeric matches from last to first and uses 0 if none is found. Lookup positions start at 1; lookup ranges must be valid, and XLOOKUP uses equal-length one-dimensional ranges. Lookups calculate locally and export as text. IFERROR does not mask circular references or calculation limits. Formula fills adjust relative references; ordinary fills and sorting keep written addresses."
            ));
            if let Some(example) = self.shown_sheets().and_then(|s| s.example(table)) {
                panel = panel.child(div().text_sm().child(format!(
                    "Reference another worksheet with {example}. Use the unique heading above its table. Fill adjusts relative references within each worksheet. Cross-sheet formula export requires unchanged imported formulas and verified worksheet targets. The separate edited formula export accepts only same-sheet numeric formulas.",
                )));
            }
            if self.pending.is_some() && errors > 0 {
                panel = panel.child(div().text_sm().child(
                    "The preview contains formula errors. Saving keeps the original expressions for later editing.",
                ));
            }
            if self.pending.is_none() && !fenced {
                panel = panel.child(self.fill_controls(table, selected, busy, cx));
                let target = table.aggregate_target(selected);
                let mut actions = group().child(match target {
                    Some(cell) => format!("Insert below in {}", cell.address()),
                    None => "Select data with a blank cell below the first column.".into(),
                });
                for (i, function) in Function::ALL.into_iter().enumerate() {
                    actions = actions.child(self.button(
                        ("work.table.aggregate", i), function.name(),
                        Preview(Operation::Aggregate(function)), busy || target.is_none(), cx,
                    ));
                }
                panel = panel.child(actions);
            }
        } else {
            panel = panel.child(formulas);
        }
        if self.extend {
            panel = panel.child("Choose the opposite corner of the range.");
        } else if selected.start == selected.end {
            let text = table.text(selected.start);
            let mut value: String = text.chars().take(240).collect();
            if value.len() < text.len() {
                value.push('…');
            }
            if !value.is_empty() {
                panel = panel.child(
                    div()
                        .id("work.table.value")
                        .role(Role::Group)
                        .aria_label(text)
                        .child(value),
                );
            }
            if let Some(calc) = &self.calculation {
                if let Some(result) = calc.display(selected.start) {
                    let message = match calc.result(selected.start) {
                        Some(Err(error)) => format!("{result}  {}", error.message()),
                        _ => format!("Result  {result}"),
                    };
                    panel = panel.child(div().id("work.table.formula-result")
                        .role(Role::Status).aria_label(message.clone()).child(message));
                }
            }
        }
        panel = panel.child(
            div()
                .id("work.table.selection")
                .role(Role::Status)
                .aria_label(self.summary.clone())
                .child(self.summary.clone()),
        );
        if let Some(message) = &self.message {
            panel = panel.child(
                div()
                    .id("work.table.message")
                    .role(Role::Status)
                    .child(message.clone()),
            );
        }
        let changes = self.pending.as_ref().and_then(Edit::review_cells);
        let first = self.origin;
        let end_row = (first.row + ROWS).min(table.height());
        let end_column = (first.column + COLUMNS).min(table.width());
        let block = self.source.id().to_owned();
        let revision = self.revision;
        let mut grid = div()
            .id("work.table.grid")
            .track_focus(&crate::accessibility::tab_target(&self.focus, true))
            .role(Role::Table)
            .aria_label(format!("Work table · {}", self.summary))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let Some(grid) = view.work.objects.as_ref().and_then(|panel| panel.table.as_ref()) else {
                    return;
                };
                if !grid.focus.is_focused(window) || grid.revision != revision || grid.source.id() != block {
                    return;
                }
                let Some(command) = grid.shortcut(event) else { return };
                window.prevent_default();
                cx.stop_propagation();
                Self::dispatch(view, command, revision, &block, window, cx);
            }))
            .flex()
            .flex_col()
            .min_w_0()
            .gap_1();
        for row in std::iter::once(0).chain(first.row..end_row) {
            let mut line = div()
                .id(("work.table.row", row))
                .role(Role::Row)
                .flex()
                .gap_1()
                .min_w_0();
            for column in first.column..end_column {
                let cell = Cell { row, column };
                let text = table.text(cell);
                let result = self.calculation.as_ref().and_then(|calc| calc.display(cell));
                let display = result.as_deref().unwrap_or(&text);
                let value = if display.is_empty() {
                    "Blank".to_owned()
                } else {
                    let mut short: String = display.chars().take(12).collect();
                    if short.len() < display.len() {
                        short.push('…');
                    }
                    short.replace(['\t', '\r', '\n'], " ")
                };
                let active = selected.includes(cell);
                let inspect = changes.and_then(|v| v.binary_search_by_key(&(row, column),
                    |at| (at.row, at.column)).ok());
                let cursor = inspect == Some(self.fill_position)
                    || self.pending.is_none() && self.cursor == cell && selected.start != selected.end;
                let marker = if cursor { "▸ " } else if inspect.is_some() { "• " } else { "" };
                let fx = if result.is_some() { "ƒ " } else { "" };
                let label = format!("{marker}{} · {fx}{value}", cell.address());
                let aria = format!(
                    "{}{}, {}",
                    if cursor { "Active " } else if inspect.is_some() { "Changed " } else if active { "Selected " } else { "" },
                    cell.address(),
                    match result {
                        Some(value) => format!("formula {text}, result {value}"),
                        None if text.is_empty() => "blank".to_owned(),
                        None => text,
                    }
                );
                let offset = row * table.width() + column;
                let button = self
                    .button(
                        ("work.table.pick", offset),
                        label,
                        inspect.map_or(Select(cell), InspectFill),
                        if inspect.is_some() { busy } else { blocked || self.pending.is_some() },
                        cx,
                    )
                    .selected(active)
                    .accessibility_label(aria.clone());
                line = line.child(
                    div()
                        .id(("work.table.cell", offset))
                        .role(if row == 0 { Role::ColumnHeader } else { Role::Cell })
                        .aria_label(aria)
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(button),
                );
            }
            grid = grid.child(line);
        }
        panel = panel.child(grid);
        let nav = self.page_buttons(table, busy, cx);
        let mut copy = group()
            .child(self.button("work.table.copy-tsv",
                if active_calculation { "Copy source cells" } else { "Copy cells" },
                Copy(Format::Tsv), busy, cx))
            .child(self.button("work.table.copy-csv",
                if active_calculation { "Copy source CSV" } else { "Copy CSV" },
                Copy(Format::Csv), busy, cx));
        if active_calculation {
            copy = copy
                .child(self.button("work.table.copy-values", "Copy values", CopyValues(Format::Tsv), busy, cx))
                .child(self.button("work.table.copy-values-csv", "Copy values CSV", CopyValues(Format::Csv), busy, cx))
                .child(div().text_sm().child("Ctrl+C copies source cells. Ctrl+Shift+C copies values."));
        }
        panel = panel.child(nav).child(copy);
        if self.pending.is_some() || fenced {
            return panel;
        }
        panel = panel.child(self.search_panel(busy, cx));
        panel = panel.child(
            div().text_sm().child(
                "Arrows move one cell. Ctrl+arrows jump to a data edge or across blanks. Hold Shift to extend the selection. Shift+Space selects rows and Ctrl+Space selects columns. Enter edits a cell. Ctrl+C copies and Ctrl+V previews a paste. Ctrl+G accepts cells, ranges like $A$2:B8, rows (2:8) or columns (B:D).",
            ),
        );
        panel = panel.child(
            group()
                .child(
                    self.button(
                        "work.table.data",
                        "Cell tools",
                        Structure,
                        busy || !self.structure,
                        cx,
                    )
                    .selected(!self.structure),
                )
                .child(
                    self.button(
                        "work.table.structure",
                        "Rows and columns",
                        Structure,
                        busy || self.structure,
                        cx,
                    )
                    .selected(self.structure),
                ),
        );
        use Operation::*;
        let operations: &[Operation] = if self.structure {
            &[
                AppendRow,
                InsertRows,
                MoveUp,
                MoveDown,
                DeleteRows,
                AppendColumn,
                InsertColumns,
                MoveLeft,
                MoveRight,
                DeleteColumns,
                RemoveDuplicateRows,
                RemoveBlankRows,
            ]
        } else {
            &[
                Paste(Format::Tsv),
                Paste(Format::Csv),
                FillDown,
                FillRight,
                Trim,
                Clear,
                SortAscending,
                SortDescending,
                PasteTransposed,
                PasteTiled,
                FillUp,
                FillLeft,
                SortColumnsAscending,
                SortColumnsDescending,
            ]
        };
        let mut tools = group();
        for (index, &op) in operations.iter().enumerate() {
            let id = if self.structure {
                "work.table.structure-tool"
            } else {
                "work.table.cell-tool"
            };
            tools = tools.child(self.button(
                (id, index),
                op.label(),
                Preview(op),
                busy || !table.allows(selected, op),
                cx,
            ));
        }
        if self.structure {
            panel = panel.child(self.button(
                "work.table.track-references",
                if self.track_references { "Track formula references · On" } else { "Track formula references · Off" },
                ToggleReferences, busy, cx,
            ).selected(self.track_references))
            .child(div().text_sm().child(if self.track_references {
                "Insert, delete and move update references to these cells on this sheet and other workbook sheets, including $ addresses. If a reference would be lost or a range split, review the formula first. Sorting and cleanup keep addresses as written."
            } else {
                "Row and column edits keep formulas as written. Enable tracking to adjust references on this sheet and other workbook sheets when inserting, deleting or moving cells."
            }));
        }
        let help = if self.structure {
            "Cleanup checks every column of the selected data rows and skips headings. It keeps the first copy of each exact match. Blank rows contain only empty cells or whitespace."
        } else {
            "Paste at one cell or into a matching range. CSV uses commas unless its first line explicitly declares sep=; for semicolons. Transpose swaps rows and columns. Repeat fills a range with whole copies. Both use tab-separated cells. Ctrl+D and Ctrl+R repeat text down or right. Choose Calculate formulas to fill with adjusted references. Sort moves full data rows, comparing selected columns from left to right when you choose multiple keys."
        };
        panel.child(tools).child(div().text_sm().child(help))
    }
}

// Escape from review returns to an existing editor so uncommitted input is
// not silently discarded. Explicit discard remains available on the panel.
fn escape_preview_command(inline: bool, formula: bool) -> Command {
    if inline { Command::ReviseInline }
    else if formula { Command::ReviseFormula }
    else { Command::Discard }
}

// Discard clears the entire corresponding editor draft, not just the preview.
fn discard_preview_label(inline: bool, formula: bool) -> &'static str {
    if inline { "Discard cell edits" }
    else if formula { "Discard formula draft" }
    else { "Discard preview" }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn table_discard_label_describes_the_draft_it_removes() {
    assert!(matches!(escape_preview_command(true, false), Command::ReviseInline));
    assert!(matches!(escape_preview_command(false, true), Command::ReviseFormula));
    assert!(matches!(escape_preview_command(false, false), Command::Discard));
    assert_eq!(discard_preview_label(true, false), "Discard cell edits");
    assert_eq!(discard_preview_label(false, true), "Discard formula draft");
    assert_eq!(discard_preview_label(false, false), "Discard preview");
}
