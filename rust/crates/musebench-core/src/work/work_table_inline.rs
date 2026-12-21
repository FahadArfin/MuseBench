//! Direct edits across grid pages. Retain only changed strings, leaving the
//! original JSON types intact for untouched cells and edits that were undone.
use super::{Cell, Edit, Operation, Selection, Table, MAX_DOCUMENT_BYTES};
use std::collections::BTreeMap;

pub struct CellDraft {
    source: Table,
    edits: BTreeMap<Cell, String>,
    bytes: usize,
}

impl CellDraft {
    pub fn new(source: &Table) -> Self {
        Self { source: source.clone(), edits: BTreeMap::new(), bytes: 0 }
    }

    /// Walk the actual table in row order, independent of the visible page.
    /// At either boundary Tab returns to the surrounding editor controls.
    pub fn neighbor(&self, from: Cell, reverse: bool) -> Option<Cell> {
        let offset = self.source.field(from)?;
        let next = if reverse { offset.checked_sub(1)? } else { offset.checked_add(1)? };
        let width = self.source.width();
        let target = Cell { row: next / width, column: next % width };
        self.source.field(target).map(|_| target)
    }

    pub fn destination(&self, address: &str) -> Option<Cell> {
        let cell = Cell::parse(address)?;
        self.source.field(cell).map(|_| cell)
    }

    pub fn text(&self, cell: Cell) -> String {
        self.edits.get(&cell).cloned().unwrap_or_else(|| self.source.text(cell))
    }

    /// Validate each page before replacing any entries. Count removed drafts
    /// first so moving long text between two cells does not use extra budget.
    pub fn stage(&mut self, page: &BTreeMap<Cell, String>) -> Result<(), String> {
        let mut bytes = self.bytes;
        for cell in page.keys() {
            bytes -= self.edits.get(cell).map_or(0, String::len);
        }
        let mut changed = Vec::new();
        for (&cell, text) in page {
            if self.source.field(cell).is_none() {
                return Err("This cell is outside the table.".into());
            }
            if *text == self.source.text(cell) {
                continue;
            }
            let limit = if cell.row == 0 && self.source.slide.is_some() { 1000 } else { 10_000 };
            if text.encode_utf16().count() > limit {
                return Err(format!("{} allows up to {limit} characters.", cell.address()));
            }
            if text.chars().any(|c| c < ' ' && !matches!(c, '\r' | '\n' | '\t')) {
                return Err(format!("Remove control characters from {}.", cell.address()));
            }
            bytes = bytes.checked_add(text.len()).filter(|&n| n <= MAX_DOCUMENT_BYTES)
                .ok_or("These cell edits exceed the Work size limit.")?;
            changed.push((cell, text));
        }
        for cell in page.keys() {
            self.edits.remove(cell);
        }
        for (cell, text) in changed {
            self.edits.insert(cell, text.clone());
        }
        self.bytes = bytes;
        Ok(())
    }

    pub fn preview(&self) -> Result<Edit, &'static str> {
        let first = self.edits.keys().next().copied().ok_or("No cells have changed.")?;
        let mut range = Selection::between(first, first);
        let mut block = self.source.block.as_ref().clone();
        for (&cell, text) in &self.edits {
            range.start.column = range.start.column.min(cell.column);
            range.end.column = range.end.column.max(cell.column);
            range.start.row = range.start.row.min(cell.row);
            range.end.row = range.end.row.max(cell.row);
            let slot = if cell.row == 0 {
                &mut block["columns"][cell.column]
            } else {
                &mut block["rows"][cell.row - 1][cell.column]
            };
            *slot = text.as_str().into();
        }
        self.source.finish_preview(
            block, Operation::EditCells, range, None, Some(self.edits.keys().copied().collect()),
        )
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use serde_json::json;

    fn draft() -> CellDraft {
        CellDraft::new(&Table {
            block: std::sync::Arc::new(json!({
                "type": "table", "id": "measurements",
                "columns": ["A", "B", "C", "D", "E"],
                "rows": vec![json!([42, "", "", "", "='Other sheet'!A2"]); 9]
            })),
            slide: None,
        })
    }

    #[test]
    fn table_inline_navigation_visits_each_heading_and_data_cell_once() {
        let draft = draft();
        let mut cell = Cell::default();
        assert_eq!(draft.neighbor(cell, true), None);
        for index in 1..50 {
            let next = draft.neighbor(cell, false).unwrap();
            assert_eq!(next, Cell { row: index / 5, column: index % 5 });
            assert_eq!(draft.neighbor(next, true), Some(cell));
            cell = next;
        }
        assert_eq!(cell.address(), "E10");
        assert_eq!(draft.neighbor(cell, false), None);
        assert_eq!(draft.neighbor(Cell { row: 1, column: 5 }, true), None);
        assert_eq!(draft.destination(" $e$10 "), Some(cell));
        for input in ["1:3", "A2:B4", "A:A", "F1", "A11", "A0", "Other!A1"] {
            assert_eq!(draft.destination(input), None);
        }
    }

    #[test]
    fn table_inline_navigation_keeps_distant_drafts_and_rejects_invalid_pages_atomically() {
        let mut draft = draft();
        let first = draft.destination("D1").unwrap();
        let last = draft.destination("E10").unwrap();
        draft.stage(&BTreeMap::from([(first, "City".into())])).unwrap();
        draft.stage(&BTreeMap::from([(last, "last".into())])).unwrap();
        assert!(draft.stage(&BTreeMap::from([
            (first, "changed".into()), (last, "🌙".repeat(5001)),
        ])).is_err());
        assert_eq!(draft.text(first), "City");
        assert_eq!(draft.text(last), "last");
        let edit = draft.preview().unwrap();
        assert_eq!(edit.review_cells().unwrap(), &[first, last]);
        assert_eq!(edit.table().block["rows"][0][0], json!(42));
        assert_eq!(edit.table().block["rows"][0][4], json!("='Other sheet'!A2"));
    }
}
