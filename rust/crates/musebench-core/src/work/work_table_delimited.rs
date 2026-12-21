//! Plain-text clipboard interchange for Work tables. Never evaluate cell text.
use super::{Cell, Selection, Table};
use crate::work::{legacy_export::csv_cell, limits::MAX_DOCUMENT_BYTES};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Csv,
    Tsv,
}

impl Format {
    fn delimiter(self) -> char {
        match self {
            Self::Csv => ',',
            Self::Tsv => '\t',
        }
    }
}

impl Table {
    pub fn copy(&self, selection: Selection, format: Format) -> Option<String> {
        self.copy_with(selection, format, |_| None)
    }

    pub(super) fn copy_with(
        &self,
        selection: Selection,
        format: Format,
        mut display: impl FnMut(Cell) -> Option<Value>,
    ) -> Option<String> {
        if !self.contains(selection) {
            return None;
        }
        let mut output = String::new();
        for row in selection.rows() {
            if row != selection.start.row {
                output.push_str("\r\n");
            }
            for column in selection.columns() {
                if column != selection.start.column {
                    output.push(format.delimiter());
                }
                // Share Work's spreadsheet formula escape policy, including for
                // text with whitespace before a formula prefix. Numbers stay numbers.
                let replacement = display(Cell { row, column });
                let quoted = csv_cell(replacement.as_ref().unwrap_or_else(|| self.value(row, column)));
                let inner = &quoted[1..quoted.len() - 1];
                // Quote empty cells too, so a final blank row is distinguishable
                // from the optional line ending emitted by spreadsheet apps.
                // A leading BOM in pasted input is treated as a file marker.
                // Quote a real leading U+FEFF so copying preserves cell data.
                let leading_bom = row == selection.start.row && column == selection.start.column
                    && inner.starts_with('\u{feff}');
                if format == Format::Tsv && !leading_bom && !inner.is_empty() && !inner.contains(['"', '\r', '\n', '\t']) {
                    output.push_str(inner);
                } else {
                    output.push_str(&quoted);
                }
            }
        }
        if format == Format::Csv {
            output.push_str("\r\n");
        }
        Some(output)
    }
}

/// Preserve intentional empty records, final empty fields, quoted separators,
/// and line endings inside cells. Reject partial records before a preview exists.
pub(super) fn parse(
    text: &str,
    format: Format,
    max_rows: usize,
    max_columns: usize,
) -> Result<Vec<Vec<Value>>, &'static str> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err("Paste at most 16 MiB of text.");
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // Excel may explicitly declare the CSV separator in the first line. Do
    // not guess delimiters: an ordinary semicolon is still cell content.
    let (text, delimiter) = if format == Format::Csv {
        match text.find(['\r', '\n']) {
            Some(end) if text[..end].eq_ignore_ascii_case("sep=;") => {
                let tail = &text[end..];
                let rest = tail.strip_prefix("\r\n").unwrap_or(&tail[1..]);
                (rest, ';')
            }
            _ => (text, format.delimiter()),
        }
    } else { (text, format.delimiter()) };
    if text.is_empty() {
        return Err("Copy a rectangular table or range first.");
    }
    let mut input = text.chars().peekable();
    let mut rows = Vec::<Vec<Value>>::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut closed = false;
    loop {
        let ch = input.next();
        if quoted {
            match ch {
                None => return Err("A quoted cell has no closing quote."),
                Some('"') if input.peek() == Some(&'"') => {
                    input.next();
                    field.push('"');
                }
                Some('"') => {
                    quoted = false;
                    closed = true;
                }
                Some(c) => field.push(c),
            }
            continue;
        }
        if ch.is_none() || ch == Some(delimiter) || matches!(ch, Some('\r' | '\n')) {
            if row.len() >= max_columns || rows.len() >= max_rows {
                return Err("The pasted range would exceed the table dimensions.");
            }
            if field.encode_utf16().count() > 10_000 {
                return Err("A pasted cell exceeds 10,000 characters.");
            }
            if field.chars().any(|c| c < ' ' && !matches!(c, '\n' | '\r' | '\t')) {
                return Err("Remove control characters from the pasted data.");
            }
            row.push(Value::String(std::mem::take(&mut field)));
            closed = false;
            if ch == Some(delimiter) {
                continue;
            }
            if rows.first().is_some_and(|first| first.len() != row.len()) {
                return Err("Use the same number of cells in each pasted row.");
            }
            rows.push(std::mem::take(&mut row));
            if ch == Some('\r') && input.peek() == Some(&'\n') {
                input.next();
            }
            if input.peek().is_none() {
                break;
            }
        } else if closed {
            return Err("Unexpected text follows a closing quote.");
        } else if ch == Some('"') && field.is_empty() {
            quoted = true;
        } else if ch == Some('"') && format == Format::Csv {
            return Err("Use doubled quotes inside a quoted CSV cell.");
        } else if let Some(c) = ch {
            field.push(c);
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn declared_semicolon_csv_keeps_quoted_newlines_and_blank_final_record() {
        let parsed = parse("\u{feff}sep=;\r\n\"one;two\";\"a\r\nb\"\r\n\"\";\"\"\r\n", Format::Csv, 3, 2).unwrap();
        assert_eq!(parsed, vec![vec![json!("one;two"),json!("a\r\nb")],vec![json!(""),json!("")]]);
        assert_eq!(parse("a;b", Format::Csv, 1, 2).unwrap(), vec![vec![json!("a;b")]]);
        assert_eq!(parse("SEP=;\nx;y\n", Format::Csv, 1, 2).unwrap(), vec![vec![json!("x"),json!("y")]]);
        assert_eq!(parse("sep=;\rx;y\r", Format::Csv, 1, 2).unwrap(), vec![vec![json!("x"),json!("y")]]);
        assert_eq!(parse("sep=;\r\"a\rb\";c\r", Format::Csv, 1, 2).unwrap(), vec![vec![json!("a\rb"),json!("c")]]);
        assert!(parse("sep=;\n\"unclosed", Format::Csv, 1, 2).is_err());
    }

    #[test]
    fn tsv_copy_preserves_a_leading_bom_as_cell_text() {
        let table = Table { block: std::sync::Arc::new(json!({"type":"table", "id":"t",
            "columns":["\u{feff}Title"], "rows":[["\u{feff}Value"]]})), slide: None };
        let text = table.copy(table.all(), Format::Tsv).unwrap();
        assert!(text.starts_with('"'));
        assert_eq!(parse(&text, Format::Tsv, 2, 1).unwrap(),
            vec![vec![json!("\u{feff}Title")], vec![json!("\u{feff}Value")]]);
        assert_eq!(parse("\u{feff}Title", Format::Tsv, 1, 1).unwrap(), vec![vec![json!("Title")]]);
    }

    #[test]
    fn safety_prefix_is_not_removed_on_import() {
        let escaped = csv_cell(&json!(" =1+1"));
        assert_eq!(parse(&escaped, Format::Csv, 1, 1).unwrap(), vec![vec![json!("' =1+1")]]);
        assert_eq!(parse("sep=;\n\"'=1+1\"", Format::Csv, 1, 1).unwrap(), vec![vec![json!("'=1+1")]]);
    }
}
