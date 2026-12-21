use super::{property, Node, Result, Value, INVALID, LIMIT, MAX_COLUMNS};

#[derive(Clone, Copy, Default)]
pub(super) struct Span {
    rows_below: usize,
    follower: bool,
}

impl Span {
    pub(super) fn read(cell: Node<'_, '_>) -> Result<Self> {
        let rows = property(cell, "rowSpan")?
            .unwrap_or("1")
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=1001).contains(n))
            .ok_or(INVALID)?;
        let follower = match property(cell, "vMerge")? {
            None | Some("0" | "false") => false,
            Some("1" | "true") => true,
            _ => return Err(INVALID),
        };
        Ok(Self {
            rows_below: rows - 1,
            follower,
        })
    }
}

// Work has a rectangular grid. Keep the anchor text once, preserve any
// explicit follower text, and insert blanks for omitted vertical followers.
#[derive(Default)]
pub(in super::super) struct Vertical {
    remaining: Vec<usize>,
}

impl Vertical {
    pub(super) fn align(&mut self, cells: Vec<Value>, spans: Vec<Span>) -> Result<Vec<Value>> {
        debug_assert_eq!(cells.len(), spans.len());
        let mut row = Vec::with_capacity(cells.len().max(self.remaining.len()));
        let mut next: Vec<_> = self.remaining.iter().map(|n| n.saturating_sub(1)).collect();
        for (value, span) in cells.into_iter().zip(spans) {
            if !span.follower {
                while self.remaining.get(row.len()).is_some_and(|&n| n > 0) {
                    row.push(Value::String(String::new()));
                }
            }
            let column = row.len();
            if column >= MAX_COLUMNS {
                return Err(LIMIT);
            }
            if column >= next.len() {
                next.push(0);
            }
            next[column] = next[column].max(span.rows_below);
            row.push(value);
        }
        if let Some(last) = self.remaining.iter().rposition(|&n| n > 0) {
            if last >= row.len() {
                row.resize_with(last + 1, || Value::String(String::new()));
            }
        }
        self.remaining = next;
        Ok(row)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Row;
    use super::*;

    fn rows(xml: &str) -> Result<Vec<Vec<Value>>> {
        let doc = roxmltree::Document::parse(xml).map_err(|_| INVALID)?;
        let mut vertical = Vertical::default();
        let mut result = Vec::new();
        for tr in doc.root_element().children().filter(Node::is_element) {
            let mut row = Row::default();
            for tc in tr.children().filter(Node::is_element) {
                row.push(tc, tc.text().unwrap_or("").to_string())?;
            }
            result.push(row.aligned(&mut vertical)?);
        }
        Ok(result)
    }

    #[test]
    fn omitted_and_explicit_followers_keep_adjacent_text_aligned() {
        for mid in [
            "",
            r#"<c vMerge="1"/>"#,
            r#"<c vMerge="true" gridSpan="2"/>"#,
            r#"<c vMerge="1"/><c vMerge="1" hMerge="1"/>"#,
        ] {
            let input = format!(
                r#"<t><r><c>A</c><c gridSpan="2" rowSpan="2">B</c><c>C</c></r>
                <r><c>D</c>{mid}<c>E</c></r><r><c>F</c><c>G</c></r></t>"#
            );
            let grid = rows(&input).unwrap();
            assert_eq!(grid[0], ["A", "B", "", "C"]);
            assert_eq!(grid[1], ["D", "", "", "E"]);
            assert_eq!(grid[2], ["F", "G"]);
        }
    }
    #[test]
    fn span_extent_decrements_across_empty_rows_and_rejects_bad_input() {
        let grid = rows(r#"<t><r><c rowSpan="3">X</c></r><r/><r><c>Y</c></r><r><c>Z</c></r></t>"#)
            .unwrap();
        assert_eq!(grid[1], [""]);
        assert_eq!(grid[2], ["", "Y"]);
        assert_eq!(grid[3], ["Z"]);
        for attr in [r#"rowSpan="0""#, r#"rowSpan="1002""#, r#"vMerge="maybe""#] {
            assert!(rows(&format!("<t><r><c {attr}/></r></t>")).is_err());
        }
        assert!(rows(r#"<t><r><c gridSpan="100" rowSpan="2"/></r><r><c/></r></t>"#).is_err());
    }
}
