//! Fill a selected data range from its original edge or top-left formula.
//! The table preview is the only mutation target. Never use a just-written
//! formula as a source, even for a fill spanning both axes.
use super::{formula, Cell, Selection, Table};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormulaFill {
    Down,
    Right,
    Up,
    Left,
    Rectangle,
}

#[derive(Clone, Debug)]
pub struct FormulaChanges {
    pub cells: Arc<[Cell]>,
    pub replaced: usize,
    /// Occupied destinations deliberately left intact when filling blanks.
    pub skipped: usize,
}

/// Keep a failed fill's coordinates out of saved edits. The general table
/// preview API returns static messages. The grid can also name the exact pair.
#[derive(Default)]
pub(super) struct FillOptions {
    pub scope: Option<formula::FillScope>,
    pub empty_only: bool,
    pub failed_at: Option<(Cell, Cell)>,
}

impl FormulaFill {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Down => "Fill formulas down",
            Self::Right => "Fill formulas right",
            Self::Up => "Fill formulas up",
            Self::Left => "Fill formulas left",
            Self::Rectangle => "Fill range from top-left formula",
        }
    }

    pub fn source(self, selection: Selection, target: Cell) -> Cell {
        match self {
            Self::Down => Cell {
                row: selection.start.row,
                ..target
            },
            Self::Up => Cell {
                row: selection.end.row,
                ..target
            },
            Self::Right => Cell {
                column: selection.start.column,
                ..target
            },
            Self::Left => Cell {
                column: selection.end.column,
                ..target
            },
            Self::Rectangle => selection.start,
        }
    }

    fn seeds(self, selection: Selection) -> Selection {
        Selection::between(
            self.source(selection, selection.start),
            self.source(selection, selection.end),
        )
    }

    pub(super) fn available(self, table: &Table, selection: Selection) -> bool {
        let (start, end) = (selection.start, selection.end);
        if start.row == 0 {
            return false;
        }
        let space = match self {
            Self::Down | Self::Up => start.row < end.row,
            Self::Right | Self::Left => start.column < end.column,
            Self::Rectangle => start.row < end.row && start.column < end.column,
        };
        let edge = self.seeds(selection);
        space
            && edge.rows().all(|r| {
                edge.columns().all(|c| {
                    table
                        .value(r, c)
                        .as_str()
                        .is_some_and(|text| text.starts_with('='))
                })
            })
    }

    pub(super) fn preview(
        self,
        table: &Table,
        selection: Selection,
        rows: &mut [Value],
        options: &mut FillOptions,
    ) -> Result<FormulaChanges, &'static str> {
        let mut cells = Vec::new();
        let mut replaced = 0;
        let mut skipped = 0;
        let mut budget = formula::MAX_SOURCE_BYTES;
        let edge = self.seeds(selection);
        let last = table.all().end;
        for row in edge.rows() {
            for column in edge.columns() {
                let seed = Cell { row, column };
                let expression = table
                    .value(row, column)
                    .as_str()
                    .and_then(|s| s.strip_prefix('='))
                    .ok_or("Each source cell must contain a formula.")?;
                // Parse once, and only when this seed has work to do. A fully
                // occupied lane may contain an unsupported imported expression.
                let mut template = None;
                let mut span = selection;
                match self {
                    Self::Down | Self::Up => {
                        span.start.column = column;
                        span.end.column = column;
                    }
                    Self::Right | Self::Left => {
                        span.start.row = row;
                        span.end.row = row;
                    }
                    Self::Rectangle => {}
                }
                for r in span.rows() {
                    for c in span.columns() {
                        let destination = Cell { row: r, column: c };
                        if destination == seed {
                            continue;
                        }
                        // Whitespace, formulas and numeric zero all carry content.
                        // A protected cell must not fail a shift we won't perform.
                        let old = table.value(r, c).as_str();
                        if options.empty_only && old != Some("") {
                            skipped += 1;
                            continue;
                        }
                        options.failed_at = Some((seed, destination));
                        let source = template.get_or_insert_with(|| {
                            formula::SharedFormula::in_scope(expression, seed, last, options.scope.as_ref())
                        }).as_ref().map_err(|error| error.message())?;
                        let translated = source.shifted(destination).ok_or(
                            "A shifted reference would leave its worksheet or exceed the formula length limit. Shorten the range or lock the reference with $."
                        )?;
                        options.failed_at = None;
                        budget = budget
                            .checked_sub(translated.len() + 1)
                            .ok_or("Fill a smaller range. The copied formulas exceed 2 MiB.")?;
                        let value = format!("={translated}");
                        if old == Some(value.as_str()) {
                            continue;
                        }
                        if old != Some("") {
                            replaced += 1;
                        }
                        rows[r][c] = value.into();
                        cells.push(destination);
                    }
                }
            }
        }
        if options.empty_only && cells.is_empty() {
            return Err("There are no empty destinations in this range.");
        }
        cells.sort_unstable_by_key(|cell| (cell.row, cell.column));
        Ok(FormulaChanges {
            cells: cells.into(),
            replaced,
            skipped,
        })
    }
}
