//! A bounded grid over a reviewed Work document block or slide table.
//! Row 1 holds headings. Row 2 maps to the first data row in both formats.
//! Only the table data crosses the edit boundary. The parent keeps its ID,
//! source attribution, geometry, style and all other fields.
use crate::work::{
    WorkContext, blocks,
    creative_edit::controls::Controls,
    json::js_stringify,
    limits::{MAX_DOCUMENT_BYTES, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS},
};
use serde_json::{Value, json};
use std::{cmp::Ordering, collections::BTreeSet, ops::RangeInclusive, sync::Arc};

#[path = "work_table_delimited.rs"]
mod delimited;
pub use delimited::Format;
#[path = "work_table_fill.rs"]
mod fill;
pub use fill::{FormulaChanges, FormulaFill};
#[path = "work_table_formula.rs"]
pub mod formula;
#[path = "work_table_search.rs"]
mod search;
#[path = "work_table_inline.rs"]
mod inline;
#[path = "work_table_navigation.rs"]
mod navigation;
pub use navigation::Direction;
#[path = "work_table_tracking.rs"]
mod tracking;
pub use tracking::RelatedFormula;
pub use inline::CellDraft;
#[path = "work_table_structure.rs"]
mod structure;
#[path = "work_table_xlsx.rs"]
pub mod workbook;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cell {
    pub row: usize,
    pub column: usize,
}

impl Cell {
    pub fn address(self) -> String {
        let mut letters = String::new();
        let mut n = self.column;
        loop {
            letters.insert(0, char::from(b'A' + (n % 26) as u8));
            if n < 26 {
                break;
            }
            n = n / 26 - 1;
        }
        format!("{letters}{}", self.row.saturating_add(1))
    }

    fn parse(address: &str) -> Option<Self> {
        let address = address.trim();
        // Let users jump to either endpoint exactly as written in a formula.
        let address = address.strip_prefix('$').unwrap_or(address);
        let (letters, digits) = address.split_at(address.find(|c: char| c.is_ascii_digit())?);
        Some(Self {
            column: Self::parse_column(letters.strip_suffix('$').unwrap_or(letters))?,
            row: Self::parse_row(digits)?,
        })
    }

    fn parse_row(digits: &str) -> Option<usize> {
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse::<usize>().ok()?.checked_sub(1)
    }

    fn parse_column(letters: &str) -> Option<usize> {
        let mut column = 0usize;
        for letter in letters.bytes() {
            if !letter.is_ascii_alphabetic() {
                return None;
            }
            column = column
                .checked_mul(26)?
                .checked_add(usize::from(letter.to_ascii_uppercase() - b'A' + 1))?;
        }
        column.checked_sub(1)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub start: Cell,
    pub end: Cell,
}

impl Selection {
    pub fn between(a: Cell, b: Cell) -> Self {
        Self {
            start: Cell {
                row: a.row.min(b.row),
                column: a.column.min(b.column),
            },
            end: Cell {
                row: a.row.max(b.row),
                column: a.column.max(b.column),
            },
        }
    }

    pub fn address(self) -> String {
        if self.start == self.end {
            self.start.address()
        } else {
            format!("{}:{}", self.start.address(), self.end.address())
        }
    }

    fn rows(self) -> RangeInclusive<usize> {
        self.start.row..=self.end.row
    }

    fn columns(self) -> RangeInclusive<usize> {
        self.start.column..=self.end.column
    }

    pub fn includes(self, cell: Cell) -> bool {
        self.rows().contains(&cell.row) && self.columns().contains(&cell.column)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    EditCells,
    Formula,
    FillFormula(FormulaFill),
    Aggregate(formula::Function),
    Paste(Format),
    PasteTransposed,
    PasteTiled,
    FillDown,
    FillRight,
    FillUp,
    FillLeft,
    Clear,
    Trim,
    SortAscending,
    SortDescending,
    SortColumnsAscending,
    SortColumnsDescending,
    RemoveDuplicateRows,
    RemoveBlankRows,
    AppendRow,
    AppendColumn,
    InsertRows,
    DeleteRows,
    InsertColumns,
    DeleteColumns,
    MoveUp,
    MoveDown,
    MoveLeft,
    MoveRight,
}

impl Operation {
    pub fn uses_clipboard(self) -> bool {
        matches!(self, Self::Paste(_) | Self::PasteTransposed | Self::PasteTiled)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::EditCells => "Edit cells",
            Self::Formula => "Edit formula",
            Self::FillFormula(direction) => direction.label(),
            Self::Aggregate(function) => function.name(),
            Self::Paste(Format::Csv) => "Paste CSV",
            Self::Paste(Format::Tsv) => "Paste cells",
            Self::PasteTransposed => "Paste transposed",
            Self::PasteTiled => "Repeat paste across range",
            Self::FillDown => "Fill down",
            Self::FillRight => "Fill right",
            Self::FillUp => "Fill up",
            Self::FillLeft => "Fill left",
            Self::Clear => "Clear cells",
            Self::Trim => "Trim spaces",
            Self::SortAscending => "Sort rows ascending",
            Self::SortDescending => "Sort rows descending",
            Self::SortColumnsAscending => "Sort by selected columns ascending",
            Self::SortColumnsDescending => "Sort by selected columns descending",
            Self::RemoveDuplicateRows => "Remove duplicate rows",
            Self::RemoveBlankRows => "Remove blank rows",
            Self::AppendRow => "Add row at end",
            Self::AppendColumn => "Add column at end",
            Self::InsertRows => "Insert rows above",
            Self::DeleteRows => "Delete rows",
            Self::InsertColumns => "Insert columns before",
            Self::DeleteColumns => "Delete columns",
            Self::MoveUp => "Move rows up",
            Self::MoveDown => "Move rows down",
            Self::MoveLeft => "Move columns left",
            Self::MoveRight => "Move columns right",
        }
    }
}

/// The projection shares the validated block held by the current inspector.
/// A pending preview owns only the changed block, never the full project.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    block: Arc<Value>,
    slide: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Edit {
    before: Table,
    after: Table,
    tracked: Option<Arc<tracking::Changes>>,
    operation: Operation,
    selection: Selection,
    formula_changes: Option<FormulaChanges>,
    review_cells: Option<Vec<Cell>>,
}

impl Table {
    pub fn read(page: &Controls, id: &str) -> Option<Self> {
        let (fields, slide) = if let Some(doc) = &page.document {
            (
                &doc.blocks
                    .iter()
                    .find(|b| b.id == id && b.kind == "table")?
                    .fields,
                None,
            )
        } else {
            let layer = page.layers.iter().find(|l| {
                l.id == id && !l.locked && !l.hidden && page.slide.as_ref().is_some_and(|s| s.id == l.surface)
            })?;
            (layer.scene_fields.as_ref()?, Some(layer.surface.clone()))
        };
        let block = &fields.block;
        let columns = block["columns"].as_array()?;
        let rows = block["rows"].as_array()?;
        if block["type"] != "table"
            || block["id"] != id
            || columns.is_empty()
            || rows
                .iter()
                .any(|row| row.as_array().is_none_or(|v| v.len() != columns.len()))
        {
            return None;
        }
        let table = Self {
            block: block.clone(),
            slide,
        };
        let (height, width) = table.limits();
        (rows.len() < height && columns.len() <= width).then_some(table)
    }

    pub fn id(&self) -> &str {
        self.block["id"].as_str().unwrap_or_default()
    }

    pub fn height(&self) -> usize {
        self.block["rows"].as_array().map_or(0, Vec::len) + 1
    }

    pub fn width(&self) -> usize {
        self.block["columns"].as_array().map_or(0, Vec::len)
    }

    pub fn limits(&self) -> (usize, usize) {
        if self.slide.is_some() {
            (MAX_TABLE_ROWS + 1, MAX_TABLE_COLUMNS)
        } else {
            (2001, 30)
        }
    }

    pub fn all(&self) -> Selection {
        Selection {
            start: Cell::default(),
            end: Cell {
                row: self.height() - 1,
                column: self.width() - 1,
            },
        }
    }

    pub fn select(&self, address: &str) -> Option<Selection> {
        let selection = if let Some((a, b)) = address.split_once(':') {
            let (a, b) = (a.trim(), b.trim());
            let end = self.all().end;
            if let (Some(row), Some(last)) = (Cell::parse_row(a), Cell::parse_row(b)) {
                Selection::between(Cell { row, column: 0 }, Cell { row: last, ..end })
            } else if let (Some(column), Some(last)) = (Cell::parse_column(a), Cell::parse_column(b)) {
                Selection::between(Cell { row: 0, column }, Cell { column: last, ..end })
            } else {
                Selection::between(Cell::parse(a)?, Cell::parse(b)?)
            }
        } else {
            let cell = Cell::parse(address)?;
            Selection::between(cell, cell)
        };
        self.contains(selection).then_some(selection)
    }

    fn contains(&self, selection: Selection) -> bool {
        selection.includes(selection.start) && self.all().includes(selection.end)
    }

    fn value(&self, row: usize, column: usize) -> &Value {
        if row == 0 {
            &self.block["columns"][column]
        } else {
            &self.block["rows"][row - 1][column]
        }
    }

    pub fn text(&self, cell: Cell) -> String {
        let value = self.value(cell.row, cell.column);
        match value {
            Value::String(text) => text.clone(),
            Value::Number(_) => js_stringify(value).unwrap_or_default(),
            _ => String::new(),
        }
    }

    pub fn field(&self, cell: Cell) -> Option<usize> {
        self.all()
            .includes(cell)
            .then(|| cell.row * self.width() + cell.column)
    }

    /// A blank destination contains no characters. Whitespace and zero are data.
    pub fn is_empty_cell(&self, cell: Cell) -> bool {
        self.all().includes(cell) && self.value(cell.row, cell.column).as_str() == Some("")
    }

    pub fn summary(&self, selection: Selection) -> String {
        self.summary_with(selection, None)
    }

    fn summary_with(&self, selection: Selection, preview: Option<&formula::Preview>) -> String {
        if !self.contains(selection) {
            return String::new();
        }
        let mut errors = 0;
        let (mut filled, mut numeric, mut sum) = (0usize, 0usize, 0.0f64);
        let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
        for row in selection.rows() {
            for col in selection.columns() {
                let value = self.value(row, col);
                if value.as_str() != Some("") {
                    filled += 1;
                }
                if row > 0 {
                    let amount = match preview.and_then(|p| p.result(Cell { row, column: col })) {
                        Some(Ok(n)) => Some(n),
                        Some(Err(_)) => {
                            errors += 1;
                            None
                        }
                        None => number(value),
                    };
                    if let Some(n) = amount {
                        numeric += 1;
                        sum += n;
                        min = min.min(n);
                        max = max.max(n);
                    }
                }
            }
        }
        let mut summary = format!("{} · {filled} filled", selection.address());
        if errors == 1 {
            summary.push_str(" · 1 formula error excluded");
        } else if errors > 1 {
            summary.push_str(&format!(" · {errors} formula errors excluded"));
        }
        if numeric > 0 {
            let display = |n| ryu_js::Buffer::new().format_finite(n).to_owned();
            summary.push_str(&format!(" · {numeric} numeric"));
            if sum.is_finite() {
                summary.push_str(&format!(
                    " · Sum {} · Average {}",
                    display(sum),
                    display(sum / numeric as f64)
                ));
            }
            if numeric > 1 {
                summary.push_str(&format!(" · Min {} · Max {}", display(min), display(max)));
            }
        }
        summary
    }

    /// Place an aggregate below the first selected column. A new last row
    /// is allowed, but an existing value is never overwritten by this tool.
    pub fn aggregate_target(&self, selection: Selection) -> Option<Cell> {
        if !self.contains(selection) || selection.end.row == 0 {
            return None;
        }
        let row = selection.end.row + 1;
        let column = selection.start.column;
        if row >= self.limits().0
            || (row < self.height() && self.value(row, column).as_str() != Some(""))
        {
            return None;
        }
        Some(Cell { row, column })
    }

    pub fn allows(&self, selection: Selection, operation: Operation) -> bool {
        use Operation::*;
        if !self.contains(selection) {
            return false;
        }
        let (height, width) = self.limits();
        let (start, end) = (selection.start, selection.end);
        let columns = end.column - start.column + 1;
        match operation {
            EditCells => true,
            Formula => start == end && start.row > 0,
            FillFormula(direction) => direction.available(self, selection),
            Aggregate(_) => self.aggregate_target(selection).is_some(),
            Paste(_) | PasteTransposed | Clear | Trim => true,
            PasteTiled => start != end,
            FillDown => start.row < end.row,
            FillUp => start.row > 0 && start.row < end.row,
            FillRight | FillLeft => columns > 1,
            SortAscending | SortDescending | RemoveDuplicateRows => start.row.max(1) < end.row,
            SortColumnsAscending | SortColumnsDescending => columns > 1 && start.row.max(1) < end.row,
            RemoveBlankRows => end.row > 0,
            AppendRow => self.height() < height,
            AppendColumn => self.width() < width,
            InsertRows => start.row > 0 && self.height() + end.row - start.row < height,
            DeleteRows => start.row > 0,
            InsertColumns => self.width() + columns <= width,
            DeleteColumns => columns < self.width(),
            MoveUp => start.row > 1,
            MoveDown => start.row > 0 && end.row + 1 < self.height(),
            MoveLeft => start.column > 0,
            MoveRight => end.column + 1 < self.width(),
        }
    }

    pub fn preview(
        &self,
        selection: Selection,
        operation: Operation,
        input: &str,
    ) -> Result<Edit, &'static str> {
        self.preview_with_options(selection, operation, input, &mut fill::FillOptions::default(), false)
    }

    pub fn preview_tracking(&self, selection: Selection, operation: Operation) -> Result<Edit, &'static str> {
        self.preview_with_options(selection, operation, "", &mut fill::FillOptions::default(), true)
    }

    pub fn preview_formula_fill(
        &self,
        selection: Selection,
        direction: FormulaFill,
        empty_only: bool,
    ) -> Result<Edit, String> {
        self.preview_workbook_fill(selection, direction, empty_only, None)
    }

    pub fn preview_workbook_fill(
        &self,
        selection: Selection,
        direction: FormulaFill,
        empty_only: bool,
        sheets: Option<&workbook::Sheets>,
    ) -> Result<Edit, String> {
        let scope = sheets.filter(|s| s.contains(self)).map(|s| formula::FillScope::new(self, s));
        let mut options = fill::FillOptions { empty_only, failed_at: None, scope };
        self.preview_with_options(selection, Operation::FillFormula(direction), "", &mut options, false)
            .map_err(|message| match options.failed_at {
                Some((source, target)) => format!(
                    "Cannot fill {} from {}. {message}", target.address(), source.address(),
                ),
                None => message.to_owned(),
            })
    }

    fn preview_with_options(
        &self,
        selection: Selection,
        operation: Operation,
        input: &str,
        options: &mut fill::FillOptions,
        track: bool,
    ) -> Result<Edit, &'static str> {
        use Operation::*;
        if !self.allows(selection, operation) {
            return Err("Select a range that fits this table operation.");
        }
        if operation == Formula {
            let expression = input.strip_prefix('=').ok_or("Start the formula with =.")?;
            if expression.len() > formula::MAX_EXPRESSION {
                return Err("Use at most 4,096 bytes after the equals sign.");
            }
            if expression.trim().is_empty() {
                return Err("Add an expression after the equals sign.");
            }
        }
        let (a, b) = (selection.start, selection.end);
        let mut selected = selection;
        let mut formula_changes = None;
        let mut block = self.block.as_ref().clone();
        let header = block["columns"].take();
        let rows = block["rows"].as_array_mut().ok_or("The table is unavailable.")?;
        rows.insert(0, header);
        match operation {
            EditCells => return Err("Use the inline cell editor to preview these changes."),
            Formula => rows[a.row][a.column] = input.into(),
            FillFormula(direction) => {
                formula_changes = Some(direction.preview(self, selection, rows, options)?);
            }
            Aggregate(function) => {
                let target = self.aggregate_target(selection).ok_or("Choose an empty cell below the range.")?;
                if target.row == rows.len() {
                    rows.push(Value::Array(vec!["".into(); self.width()]));
                }
                rows[target.row][target.column] = format!("={}({})", function.name(), selection.address()).into();
                selected = Selection::between(target, target);
            }
            Paste(_) | PasteTransposed | PasteTiled => {
                let (height, width) = self.limits();
                let format = match operation {
                    Paste(format) => format,
                    _ => Format::Tsv,
                };
                let transpose = operation == PasteTransposed;
                let (max_rows, max_columns) = match operation {
                    PasteTransposed => (width - a.column, height - a.row),
                    PasteTiled => (b.row - a.row + 1, b.column - a.column + 1),
                    _ => (height - a.row, width - a.column),
                };
                let data = delimited::parse(input, format, max_rows, max_columns)?;
                let (h, w) = if transpose {
                    (data[0].len(), data.len())
                } else {
                    (data.len(), data[0].len())
                };
                let end = if operation == PasteTiled {
                    if (b.row - a.row + 1) % h != 0 || (b.column - a.column + 1) % w != 0 {
                        return Err("Select a range that fits whole copies of the pasted cells.");
                    }
                    b
                } else {
                    let end = Cell {
                        row: a.row + h - 1,
                        column: a.column + w - 1,
                    };
                    if a != b && b != end {
                        return Err("Select a single starting cell or a range matching the pasted data.");
                    }
                    end
                };
                let cols = self.width().max(end.column + 1);
                if cols > self.width() {
                    for (i, row) in rows.iter_mut().enumerate() {
                        let cells = row.as_array_mut().ok_or("Invalid table row.")?;
                        for j in self.width()..cols {
                            cells.push(if i == 0 {
                                format!("Column {}", j + 1).into()
                            } else {
                                "".into()
                            });
                        }
                    }
                }
                while rows.len() <= end.row {
                    rows.push(Value::Array(vec!["".into(); cols]));
                }
                // Bound expansion before making each copy, including repeated
                // tiles. The parser always returns a nonempty rectangle of text.
                let mut budget = MAX_DOCUMENT_BYTES;
                for r in a.row..=end.row {
                    for c in a.column..=end.column {
                        let (i, j) = ((r - a.row) % h, (c - a.column) % w);
                        let value = if transpose { &data[j][i] } else { &data[i][j] };
                        let text = value.as_str().ok_or("Invalid pasted cell.")?;
                        if r == 0 && self.slide.is_some() && text.encode_utf16().count() > 1000 {
                            return Err("Slide column headings allow at most 1,000 characters.");
                        }
                        budget = budget
                            .checked_sub(text.len())
                            .ok_or("The pasted range exceeds the Work size limit.")?;
                        rows[r][c] = value.clone();
                    }
                }
                selected.end = end;
            }
            FillDown | FillUp | FillRight | FillLeft | Clear | Trim => {
                // Charge each repeated string before cloning it. A single
                // 10,000-character cell can otherwise expand to gigabytes.
                let mut budget = MAX_DOCUMENT_BYTES;
                for r in selection.rows() {
                    for c in selection.columns() {
                        let source = match operation {
                            FillDown => self.value(a.row, c),
                            FillUp => self.value(b.row, c),
                            FillRight => self.value(r, a.column),
                            FillLeft => self.value(r, b.column),
                            Trim => {
                                if let Some(text) = self.value(r, c).as_str() {
                                    rows[r][c] = text.trim().into();
                                }
                                continue;
                            }
                            Clear => {
                                rows[r][c] = "".into();
                                continue;
                            }
                            _ => unreachable!(),
                        };
                        budget = budget
                            .checked_sub(source.as_str().map_or(0, str::len))
                            .ok_or("The filled range exceeds the Work size limit.")?;
                        rows[r][c] = source.clone();
                    }
                }
            }
            SortAscending | SortDescending | SortColumnsAscending | SortColumnsDescending => {
                // Move the complete row to preserve record relationships.
                let data = &mut rows[a.row.max(1)..=b.row];
                let descending = matches!(operation, SortDescending | SortColumnsDescending);
                let last_column = match operation {
                    SortColumnsAscending | SortColumnsDescending => b.column,
                    _ => a.column,
                };
                data.sort_by(|x, y| {
                    (a.column..=last_column)
                        .map(|c| compare(&x[c], &y[c], descending))
                        .find(|&order| order != Ordering::Equal)
                        .unwrap_or(Ordering::Equal)
                });
                selected.start = Cell {
                    row: a.row.max(1),
                    column: 0,
                };
                selected.end.column = self.width() - 1;
            }
            RemoveDuplicateRows | RemoveBlankRows => {
                // Compare complete records, including cells outside the chosen
                // columns. Keep the first exact occurrence and preserve types.
                let first = a.row.max(1);
                let mut next = first;
                let mut seen = BTreeSet::new();
                for r in first..=b.row {
                    let keep = if operation == RemoveBlankRows {
                        rows[r]
                            .as_array()
                            .ok_or("Invalid table row.")?
                            .iter()
                            .any(|v| !v.as_str().is_some_and(|s| s.trim().is_empty()))
                    } else {
                        seen.insert(serde_json::to_string(&rows[r]).map_err(|_| "Invalid table row.")?)
                    };
                    if keep {
                        rows.swap(next, r);
                        next += 1;
                    }
                }
                if next > b.row {
                    return Err("No matching rows in the selection.");
                }
                rows.drain(next..=b.row);
                let start = first.min(rows.len() - 1);
                selected = Selection::between(
                    Cell { row: start, column: 0 },
                    Cell { row: (next - 1).max(start), column: self.width() - 1 },
                );
            }
            AppendRow => {
                rows.push(Value::Array(vec!["".into(); self.width()]));
                selected = Selection::between(
                    Cell {
                        row: self.height(),
                        column: 0,
                    },
                    Cell {
                        row: self.height(),
                        column: self.width() - 1,
                    },
                );
            }
            AppendColumn => {
                for (i, row) in rows.iter_mut().enumerate() {
                    row.as_array_mut().ok_or("Invalid table row.")?.push(if i == 0 {
                        format!("Column {}", self.width() + 1).into()
                    } else {
                        "".into()
                    });
                }
                selected = Selection::between(
                    Cell {
                        row: 0,
                        column: self.width(),
                    },
                    Cell {
                        row: self.height() - 1,
                        column: self.width(),
                    },
                );
            }
            InsertRows | DeleteRows | MoveUp | MoveDown => {
                match operation {
                    InsertRows => {
                        rows.splice(
                            a.row..a.row,
                            selection
                                .rows()
                                .map(|_| Value::Array(vec!["".into(); self.width()])),
                        );
                    }
                    DeleteRows => {
                        rows.drain(selection.rows());
                        selected.start.row = a.row.min(rows.len() - 1);
                        selected.end.row = selected.start.row;
                    }
                    MoveUp => {
                        rows[a.row - 1..=b.row].rotate_left(1);
                        selected.start.row -= 1;
                        selected.end.row -= 1;
                    }
                    MoveDown => {
                        rows[a.row..=b.row + 1].rotate_right(1);
                        selected.start.row += 1;
                        selected.end.row += 1;
                    }
                    _ => unreachable!(),
                }
                selected.start.column = 0;
                selected.end.column = self.width() - 1;
            }
            InsertColumns | DeleteColumns | MoveLeft | MoveRight => {
                for (i, row) in rows.iter_mut().enumerate() {
                    let cells = row.as_array_mut().ok_or("Invalid table row.")?;
                    match operation {
                        InsertColumns => {
                            cells.splice(
                                a.column..a.column,
                                selection.columns().map(|c| {
                                    if i == 0 {
                                        Value::String(format!("Column {}", self.width() + c - a.column + 1))
                                    } else {
                                        "".into()
                                    }
                                }),
                            );
                        }
                        DeleteColumns => {
                            cells.drain(selection.columns());
                        }
                        MoveLeft => cells[a.column - 1..=b.column].rotate_left(1),
                        MoveRight => cells[a.column..=b.column + 1].rotate_right(1),
                        _ => unreachable!(),
                    }
                }
                match operation {
                    DeleteColumns => {
                        let new_width = self.width() - (b.column - a.column + 1);
                        selected.start.column = a.column.min(new_width - 1);
                        selected.end.column = selected.start.column;
                    }
                    MoveLeft => {
                        selected.start.column -= 1;
                        selected.end.column -= 1;
                    }
                    MoveRight => {
                        selected.start.column += 1;
                        selected.end.column += 1;
                    }
                    _ => {}
                }
                selected.start.row = 0;
                selected.end.row = self.height() - 1;
            }
        }
        let adjusted = if track {
            Some(structure::adjust(self, rows, selection, operation)?)
        } else { None };
        let header = rows.remove(0);
        block["columns"] = header;
        self.finish_preview(block, operation, selected, formula_changes, adjusted)
    }

    fn finish_preview(
        &self,
        block: Value,
        operation: Operation,
        selected: Selection,
        formula_changes: Option<FormulaChanges>,
        review_cells: Option<Vec<Cell>>,
    ) -> Result<Edit, &'static str> {
        if block == *self.block {
            return Err("The selected cells are unchanged.");
        }
        if !crate::work::json::js_json_utf8_len(&block).is_ok_and(|n| n <= MAX_DOCUMENT_BYTES) {
            return Err("This table exceeds the Work size limit.");
        }
        if self.slide.is_none()
            && !crate::work::json::js_json_utf16_len(&block).is_ok_and(|n| n <= 8 * 1024 * 1024)
        {
            return Err("This table exceeds the document text limit.");
        }
        Ok(Edit {
            before: self.clone(),
            tracked: None,
            after: Table {
                block: Arc::new(block),
                slide: self.slide.clone(),
            },
            operation,
            selection: selected,
            formula_changes,
            review_cells,
        })
    }
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse::<f64>().ok())
        .filter(|n| n.is_finite())
}

fn compare(a: &Value, b: &Value, descending: bool) -> Ordering {
    let empty = |v: &Value| v.as_str().is_some_and(|s| s.trim().is_empty());
    let blanks = empty(a).cmp(&empty(b));
    if blanks != Ordering::Equal {
        return blanks;
    }
    let order = match (number(a), number(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => {
            let key = |v: &Value| v.as_str().unwrap_or_default().trim().to_lowercase();
            key(a).cmp(&key(b))
        }
    };
    if descending { order.reverse() } else { order }
}

impl Edit {
    pub fn table(&self) -> &Table {
        &self.after
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    pub fn operation(&self) -> Operation {
        self.operation
    }

    pub fn review_cells(&self) -> Option<&[Cell]> {
        self.review_cells.as_deref().or_else(|| self.formula_changes().map(|changes| changes.cells.as_ref()))
    }

    pub fn adjusted_formulas(&self) -> Option<&[Cell]> {
        self.review_cells.as_deref().filter(|_| self.operation.tracks_references())
    }

    pub fn formula_changes(&self) -> Option<&FormulaChanges> {
        self.formula_changes.as_ref()
    }

    pub fn permitted(&self, page: &Controls) -> bool {
        Table::read(page, self.before.id()).as_ref() == Some(&self.before)
            && self.tracked.as_ref().is_none_or(|t| t.permitted(page))
    }

    pub(crate) fn apply(&self, kind: &str, data: &mut Value, ctx: &mut WorkContext) -> Option<()> {
        let id = self.before.id();
        match (kind, self.before.slide.as_deref()) {
            ("document", None) => {
                let block = data["blocks"].as_array()?.iter().find(|b| b["id"] == id)?;
                if block != self.before.block.as_ref() {
                    return None;
                }
                let operation = json!({"type":"replaceBlock","blockId":id,"block":self.after.block.as_ref()});
                let mut proposed = data.clone();
                if let Some(tracked) = &self.tracked {
                    tracked.replace_related(&mut proposed, id)?;
                }
                let next = blocks::call("applyDocumentOperation", &[proposed, operation], ctx).ok()?;
                blocks::pagination::paginate(&next).ok()?;
                *data = next;
            }
            ("slides", Some(slide)) => {
                let surface = data["slides"]
                    .as_array_mut()?
                    .iter_mut()
                    .find(|s| s["id"] == slide)?;
                let node = surface["nodes"]
                    .as_array_mut()?
                    .iter_mut()
                    .find(|n| n["id"] == id)?;
                if node["type"] != "table"
                    || node["locked"] == true
                    || node["hidden"] == true
                    || node["opacity"].as_f64() == Some(0.)
                    || node["table"]["columns"] != self.before.block["columns"]
                    || node["table"]["rows"] != self.before.block["rows"]
                {
                    return None;
                }
                for key in ["columns", "rows"] {
                    node["table"][key] = self.after.block[key].clone();
                }
            }
            _ => return None,
        }
        Some(())
    }
}
