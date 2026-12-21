//! Spreadsheet navigation uses stored contents, independent of formula
//! evaluation, number formatting and the current desktop viewport.
use super::{Cell, Table};

#[derive(Clone, Copy)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    fn step(self, cell: Cell, last: Cell) -> Option<Cell> {
        match self {
            Self::Up => Some(Cell { row: cell.row.checked_sub(1)?, ..cell }),
            Self::Down if cell.row < last.row => Some(Cell { row: cell.row + 1, ..cell }),
            Self::Left => Some(Cell { column: cell.column.checked_sub(1)?, ..cell }),
            Self::Right if cell.column < last.column => Some(Cell { column: cell.column + 1, ..cell }),
            _ => None,
        }
    }
}

impl Table {
    /// With a filled neighbor, move to the far end of the current filled
    /// region. Otherwise cross blanks to the next entry or the table edge.
    /// Heading cells participate just like the data rows below them.
    pub fn data_edge(&self, from: Cell, direction: Direction) -> Option<Cell> {
        let bounds = self.all();
        if !bounds.includes(from) {
            return None;
        }
        let Some(first) = direction.step(from, bounds.end) else { return Some(from) };
        let filled = |at: Cell| !self.is_empty_cell(at);
        let contiguous = filled(from) && filled(first);
        let mut at = first;
        while let Some(next) = direction.step(at, bounds.end) {
            if contiguous {
                if !filled(next) { break; }
            } else if filled(at) {
                break;
            }
            at = next;
        }
        Some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::{Cell, Direction::*, Table};
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn table_data_edge_crosses_blanks_and_respects_formula_source() {
        let table = Table {
            block: Arc::new(json!({
                "type": "table", "id": "cash",
                "columns": ["Period", "Start", "Change", "", "", "End", ""],
                "rows": [["Jan", 0, " ", "", "", "='FY 25'!A2", ""]]
            })),
            slide: None,
        };
        let at = |column| Cell { row: 1, column };
        for (from, direction, expected) in [
            (0, Right, 2), (2, Right, 5), (5, Right, 6), (6, Right, 6),
            (6, Left, 5), (5, Left, 2), (2, Left, 0), (0, Left, 0),
            (3, Right, 5), (4, Left, 2), (3, Left, 2),
        ] {
            assert_eq!(table.data_edge(at(from), direction), Some(at(expected)));
        }
        assert_eq!(table.data_edge(at(7), Left), None);
        assert_eq!(table.text(at(5)), "='FY 25'!A2");
    }

    #[test]
    fn table_data_edge_reaches_headings_across_pages_and_stops_at_limits() {
        let mut rows = vec![json!(["", ""]); 2000];
        for row in &mut rows[..10] { row[0] = json!("x"); }
        rows[1998][0] = json!("tail");
        let table = Table {
            block: Arc::new(json!({"type":"table","id":"items","columns":["Item",""],"rows":rows})),
            slide: None,
        };
        let at = |row| Cell { row, column: 0 };
        for (from, direction, expected) in [
            (0, Down, 10), (10, Down, 1999), (1999, Down, 2000),
            (2000, Up, 1999), (1999, Up, 10), (10, Up, 0), (0, Up, 0),
        ] {
            assert_eq!(table.data_edge(at(from), direction), Some(at(expected)));
        }
        assert_eq!(table.data_edge(Cell { row: 0, column: 1 }, Down), Some(table.all().end));
        assert_eq!(table.data_edge(at(2001), Up), None);
    }
}
