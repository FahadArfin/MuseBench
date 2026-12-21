//! Optional reference tracking for structural grid edits. A formula fill
//! copies addresses relative to a new anchor. A structural change instead
//! follows the original cells, even for absolute references.
use super::{formula, Cell, Operation, Selection, Table};
use serde_json::Value;

#[derive(Clone, Copy)]
enum Change {
    Insert,
    Delete,
    Previous,
    Next,
}

#[derive(Clone, Copy)]
pub(super) struct Axis {
    rows: bool,
    low: usize,
    high: usize,
    change: Change,
}

impl Operation {
    pub fn tracks_references(self) -> bool {
        Axis::new(self, Selection::between(Cell::default(), Cell::default())).is_some()
    }
}

impl Axis {
    pub(super) fn new(operation: Operation, range: Selection) -> Option<Self> {
        use Operation::*;
        let (rows, change) = match operation {
            InsertRows => (true, Change::Insert),
            InsertColumns => (false, Change::Insert),
            DeleteRows => (true, Change::Delete),
            DeleteColumns => (false, Change::Delete),
            MoveUp => (true, Change::Previous),
            MoveDown => (true, Change::Next),
            MoveLeft => (false, Change::Previous),
            MoveRight => (false, Change::Next),
            _ => return None,
        };
        let (low, high) = if rows {
            (range.start.row, range.end.row)
        } else {
            (range.start.column, range.end.column)
        };
        Some(Self {
            rows,
            low,
            high,
            change,
        })
    }

    fn index(self, cell: Cell) -> usize {
        if self.rows {
            cell.row
        } else {
            cell.column
        }
    }

    fn mapped(self, mut cell: Cell, n: usize) -> Cell {
        if self.rows {
            cell.row = n;
        } else {
            cell.column = n;
        }
        cell
    }

    fn single(self, n: usize) -> Option<usize> {
        let size = self.high - self.low + 1;
        let inside = (self.low..=self.high).contains(&n);
        Some(match self.change {
            Change::Insert if n >= self.low => n + size,
            Change::Delete if inside => return None,
            Change::Delete if n > self.high => n - size,
            Change::Previous if inside => n.checked_sub(1)?,
            Change::Previous if n + 1 == self.low => self.high,
            Change::Next if inside => n + 1,
            Change::Next if n == self.high + 1 => self.low,
            _ => n,
        })
    }

    pub(super) fn point(self, cell: Cell) -> Option<Cell> {
        Some(self.mapped(cell, self.single(self.index(cell))?))
    }

    pub(super) fn range(self, a: Cell, b: Cell) -> Option<(Cell, Cell)> {
        let (first, last) = (self.index(a), self.index(b));
        let (lo, hi) = (first.min(last), first.max(last));
        let (start, end) = match self.change {
            Change::Insert => (self.single(lo)?, self.single(hi)?),
            Change::Delete => {
                let start = if lo < self.low {
                    lo
                } else {
                    self.single(lo.max(self.high + 1))?
                };
                let end = if hi > self.high {
                    self.single(hi)?
                } else {
                    hi.min(self.low.checked_sub(1)?)
                };
                if start > end {
                    return None;
                }
                (start, end)
            }
            Change::Previous | Change::Next => {
                // The permutation is a translation on each side of the
                // selection, inside it and on the displaced adjacent cell.
                // Its extrema are at these endpoints. Reject a split range.
                let mut start = usize::MAX;
                let mut end = 0;
                for n in [
                    lo,
                    hi,
                    self.low.saturating_sub(2),
                    self.low.saturating_sub(1),
                    self.low,
                    self.high,
                    self.high + 1,
                    self.high + 2,
                ] {
                    if (lo..=hi).contains(&n) {
                        let moved = self.single(n)?;
                        start = start.min(moved);
                        end = end.max(moved);
                    }
                }
                if end - start != hi - lo {
                    return None;
                }
                (start, end)
            }
        };
        let (first, last) = if first > last {
            (end, start)
        } else {
            (start, end)
        };
        Some((self.mapped(a, first), self.mapped(b, last)))
    }
}

pub(super) fn adjust(
    table: &Table,
    rows: &mut [Value],
    selection: Selection,
    operation: Operation,
) -> Result<Vec<Cell>, &'static str> {
    let axis = Axis::new(operation, selection).ok_or("Choose a row or column edit.")?;
    let mut remaining = formula::MAX_SOURCE_BYTES;
    let mut changed = Vec::new();
    let last = table.all().end;
    for (r, row) in rows.iter_mut().enumerate().skip(1) {
        for (c, value) in row
            .as_array_mut()
            .ok_or("Invalid table row.")?
            .iter_mut()
            .enumerate()
        {
            let Some(text) = value.as_str().and_then(|v| v.strip_prefix('=')) else {
                continue;
            };
            remaining = remaining
                .checked_sub(text.len() + 1)
                .ok_or("Too much formula text to adjust safely.")?;
            let parsed = formula::SharedFormula::in_table(text, Cell::default(), last)
                .map_err(|_| "A formula is outside the supported local grammar or refers outside the table. Review it before tracking references.")?;
            let next = parsed.restructured(axis)
                .ok_or("The edit would remove a referenced cell, split a range or exceed a formula limit. Review the formulas first.")?;
            if next != text {
                *value = Value::String(format!("={next}"));
                changed.push(Cell { row: r, column: c });
            }
        }
    }
    Ok(changed)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use Operation::*;

    fn grid(expr: &str) -> Table {
        Table {
            block: Arc::new(json!({"type":"table","id":"t","columns":["A","B","C"],
               "rows":[["1","a",""],["2","b",""],["3","c",""],["4","d",expr]]})),
            slide: None,
        }
    }

    #[test]
    fn structure_preserves_anchors_and_reviewed_source() {
        let formula = "=SUM($a$02:A4) + $B3";
        let t = grid(formula);
        let range = t.select("3:3").unwrap();
        let edit = t.preview_tracking(range, InsertRows).unwrap();
        assert_eq!(edit.table().block["rows"][4][2], "=SUM($a$02:A5) + $B4");
        assert_eq!(
            edit.adjusted_formulas().unwrap(),
            &[Cell { row: 5, column: 2 }]
        );
        assert_eq!(
            t.preview(range, InsertRows, "").unwrap().table().block["rows"][4][2],
            formula
        );
        let edit = t
            .preview_tracking(t.select("A:A").unwrap(), InsertColumns)
            .unwrap();
        assert_eq!(edit.table().block["rows"][3][3], "=SUM($b$02:B4) + $C3");
        assert_eq!(t.block["rows"][3][2], formula);
        assert!(t.preview_tracking(range, DeleteRows).is_err());
    }

    #[test]
    fn structure_shrinks_ranges_and_rejects_splits() {
        let t = grid("=SUM(A4 : $A$2)");
        let cut = t
            .preview_tracking(t.select("2:3").unwrap(), DeleteRows)
            .unwrap();
        assert_eq!(cut.table().block["rows"][1][2], "=SUM(A2 : $A$2)");
        assert!(t
            .preview_tracking(t.select("2:4").unwrap(), DeleteRows)
            .is_err());
        assert!(t
            .preview_tracking(t.select("4:4").unwrap(), MoveDown)
            .is_err());
        let swap = grid("=$A$2+B3")
            .preview_tracking(t.select("A:A").unwrap(), MoveRight)
            .unwrap();
        assert_eq!(swap.table().block["rows"][3][2], "=$B$2+A3");
        assert!(grid("=UNKNOWN(A1)")
            .preview_tracking(t.select("2:2").unwrap(), InsertRows)
            .is_err());
    }
}
