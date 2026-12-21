//! Bounded literal search and reviewed replacement on an immutable table.
use super::{Cell, CellDraft, Edit, Selection, Table, MAX_DOCUMENT_BYTES};
use std::collections::BTreeMap;

const MAX_QUERY_UNITS: usize = 256;
const MAX_TABLE_CELLS: usize = 100_100;

fn valid_query(query: &str) -> Result<(), &'static str> {
    if query.is_empty() || query.encode_utf16().count() > MAX_QUERY_UNITS {
        return Err("Enter search text up to 256 UTF-16 units long.");
    }
    Ok(())
}

// The query is always escaped: only literal search is supported. Regex's
// Unicode simple case folding returns byte offsets into the original text.
fn literal_pattern(query: &str, insensitive: bool) -> Result<regex::Regex, &'static str> {
    valid_query(query)?;
    regex::RegexBuilder::new(&regex::escape(query))
        .case_insensitive(insensitive)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|_| "This literal search exceeds the search limit.")
}

impl Table {
    // Borrow existing text during a sheet scan. Only numeric cells need
    // conversion to the same display string used by the grid.
    fn search_text(&self, cell: Cell) -> std::borrow::Cow<'_, str> {
        match self.value(cell.row, cell.column).as_str() {
            Some(text) => std::borrow::Cow::Borrowed(text),
            None => std::borrow::Cow::Owned(self.text(cell)),
        }
    }

    /// Row-major cell matches and their nonoverlapping occurrence counts.
    /// Search uses exact, case-sensitive source text, including headings.
    pub fn find_literal(
        &self,
        query: &str,
        include_formulas: bool,
    ) -> Result<Vec<(Cell, usize)>, &'static str> {
        self.find_literal_case(query, include_formulas, false)
    }

    /// Literal matching with optional Unicode simple case folding.
    pub fn find_literal_case(
        &self,
        query: &str,
        include_formulas: bool,
        insensitive: bool,
    ) -> Result<Vec<(Cell, usize)>, &'static str> {
        let pattern = literal_pattern(query, insensitive)?;
        if self
            .height()
            .checked_mul(self.width())
            .is_none_or(|n| n > MAX_TABLE_CELLS)
        {
            return Err("This table exceeds the search limit.");
        }
        let mut remaining = MAX_DOCUMENT_BYTES;
        let mut found = Vec::new();
        for row in 0..self.height() {
            for column in 0..self.width() {
                let cell = Cell { row, column };
                let text = self.search_text(cell);
                remaining = remaining
                    .checked_sub(text.len())
                    .ok_or("This table exceeds the search limit.")?;
                if !include_formulas && row > 0 && text.starts_with('=') {
                    continue;
                }
                let count = pattern.find_iter(&text).count();
                if count > 0 {
                    found.push((cell, count));
                }
            }
        }
        Ok(found)
    }

    /// Stage an atomic, reviewed replacement inside the exact selection.
    /// Numeric cells and existing formulas are skipped; replacement may not create formulas.
    pub fn replace_literal(
        &self,
        selection: Selection,
        query: &str,
        replacement: &str,
    ) -> Result<Edit, &'static str> {
        self.replace_literal_case(selection, query, replacement, false)
    }

    /// Stage a literal replacement using offsets from the original UTF-8 cells.
    pub fn replace_literal_case(
        &self,
        selection: Selection,
        query: &str,
        replacement: &str,
        insensitive: bool,
    ) -> Result<Edit, &'static str> {
        let pattern = literal_pattern(query, insensitive)?;
        if !self.contains(selection) {
            return Err("Select cells inside this table.");
        }
        if replacement.encode_utf16().count() > 10_000 {
            return Err("Replacement text exceeds the cell size limit.");
        }
        let mut remaining = MAX_DOCUMENT_BYTES;
        let mut changes = BTreeMap::new();
        for row in selection.rows() {
            for column in selection.columns() {
                let cell = Cell { row, column };
                let text = self.search_text(cell);
                if !self.value(row, column).is_string() || (row > 0 && text.starts_with('=')) {
                    continue;
                }
                let mut occurrences = 0usize;
                let mut removed = 0usize;
                for found in pattern.find_iter(&text) {
                    occurrences = occurrences
                        .checked_add(1)
                        .ok_or("Replacement exceeds the Work size limit.")?;
                    removed = removed
                        .checked_add(found.end() - found.start())
                        .ok_or("Replacement exceeds the Work size limit.")?;
                }
                if occurrences == 0 {
                    continue;
                }
                let next_len = occurrences
                    .checked_mul(replacement.len())
                    .and_then(|added| {
                        text.len()
                            .checked_sub(removed)
                            .and_then(|base| base.checked_add(added))
                    })
                    .ok_or("Replacement exceeds the Work size limit.")?;
                remaining = remaining
                    .checked_sub(next_len)
                    .ok_or("Replacement exceeds the Work size limit.")?;
                // NoExpand keeps '$' and every other replacement character literal.
                let next = pattern
                    .replace_all(&text, regex::NoExpand(replacement))
                    .into_owned();
                if row > 0 && next.starts_with('=') {
                    return Err("Replacement cannot create a formula.");
                }
                if next.as_str() != text.as_ref() {
                    changes.insert(cell, next);
                }
            }
        }
        let mut draft = CellDraft::new(self);
        draft.stage(&changes).map_err(|_| "Replacement exceeds the cell or Work size limit, or contains unsupported control characters.")?;
        draft.preview()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    fn table() -> Table {
        Table {
            block: Arc::new(json!({"type":"table","id":"t",
            "columns":["alpha", "=title12"], "rows":[["alpha alpha", "=alpha"], ["🌙alpha", 12]]})),
            slide: None,
        }
    }
    #[test]
    fn literal_find_is_ordered_counted_and_formula_optional() {
        let t = table();
        assert_eq!(
            t.find_literal("alpha", false).unwrap(),
            vec![
                (Cell { row: 0, column: 0 }, 1),
                (Cell { row: 1, column: 0 }, 2),
                (Cell { row: 2, column: 0 }, 1)
            ]
        );
        assert_eq!(t.find_literal("alpha", true).unwrap().len(), 4);
        assert!(t.find_literal("", true).is_err());
        assert!(t.find_literal(&"x".repeat(257), true).is_err());
        assert!(t.find_literal("ALPHA", true).unwrap().is_empty());
    }
    #[test]
    fn literal_replacement_is_reviewed_atomic_and_skips_formulas() {
        let t = table();
        let changed = t.replace_literal(t.all(), "12", "34").unwrap();
        assert_eq!(changed.after.text(Cell { row: 0, column: 1 }), "=title34");
        assert_eq!(changed.after.value(2, 1), &json!(12));
        assert_eq!(t.find_literal("title", false).unwrap().len(), 1);
        let edit = t.replace_literal(t.all(), "alpha", "beta").unwrap();
        assert_eq!(edit.after.text(Cell { row: 0, column: 0 }), "beta");
        assert_eq!(edit.after.text(Cell { row: 1, column: 0 }), "beta beta");
        assert_eq!(edit.after.text(Cell { row: 1, column: 1 }), "=alpha");
        assert_eq!(edit.review_cells().unwrap().len(), 3);
        assert!(t.replace_literal(t.all(), "alpha", "=unsafe").is_err());
        assert!(t
            .replace_literal(t.all(), "alpha", &"x".repeat(10_001))
            .is_err());
        assert_eq!(t.text(Cell { row: 1, column: 0 }), "alpha alpha");
        let one = Selection::between(Cell { row: 2, column: 0 }, Cell { row: 2, column: 0 });
        let edit = t.replace_literal(one, "alpha", "β").unwrap();
        assert_eq!(edit.after.text(Cell { row: 2, column: 0 }), "🌙β");
        assert_eq!(edit.review_cells().unwrap(), &[Cell { row: 2, column: 0 }]);
    }
    #[test]
    fn case_insensitive_literal_replacement_keeps_original_utf8_offsets() {
        let t = Table {
            block: Arc::new(json!({"type":"table","id":"t",
            "columns":["name"],"rows":[["🌙Σ σ ς K K"], ["a.* A.*"], ["=Σ"]]})),
            slide: None,
        };
        assert_eq!(t.find_literal("σ", true).unwrap()[0].1, 1);
        assert_eq!(t.find_literal_case("σ", true, true).unwrap()[0].1, 3);
        let edit = t.replace_literal_case(t.all(), "σ", "$1", true).unwrap();
        assert_eq!(
            edit.after.text(Cell { row: 1, column: 0 }),
            "🌙$1 $1 $1 K K"
        );
        assert_eq!(edit.after.text(Cell { row: 3, column: 0 }), "=Σ");
        let edit = t.replace_literal_case(t.all(), "k", "x", true).unwrap();
        assert_eq!(edit.after.text(Cell { row: 1, column: 0 }), "🌙Σ σ ς x x");
        let edit = t.replace_literal_case(t.all(), "a.*", "X", true).unwrap();
        assert_eq!(edit.after.text(Cell { row: 2, column: 0 }), "X X");
        assert!(t.replace_literal_case(t.all(), "σ", "=bad", true).is_ok());
    }
}
