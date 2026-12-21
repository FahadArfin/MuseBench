//! A contiguous slot space lets the existing iterative evaluator trace a
//! dependency across worksheet boundaries without a second recursion stack.
use super::{Cell, Error, Result, Table};
use super::super::workbook::{Sheets, tab_key};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Region {
    pub base: usize,
    pub last: Cell,
}

pub(super) type Names = BTreeMap<String, Option<Region>>;

pub(super) struct Book<'a> {
    pub tables: Vec<(Region, &'a Table)>,
    pub names: Names,
    pub count: usize,
}

impl<'a> Book<'a> {
    pub fn new(active: &'a Table, sheets: Option<&'a Sheets>) -> Self {
        let here = Region { base: 0, last: active.all().end };
        let mut book = Self {
            tables: vec![(here, active)], names: Names::new(),
            count: active.width() * active.height(),
        };
        let Some(sheets) = sheets.filter(|s| s.contains(active)) else { return book };
        for (name, table) in sheets.0.iter() {
            // A pending change takes precedence over the saved sheet, including
            // when a formula on another tab points back into the preview.
            let region = if table.id() == active.id() {
                here
            } else {
                let region = Region { base: book.count, last: table.all().end };
                book.count += table.width() * table.height();
                if book.count > 100_000 { return Self::new(active, None); }
                book.tables.push((region, table));
                region
            };
            if let Some(name) = name {
                book.names.entry(name.to_lowercase()).and_modify(|v| *v = None).or_insert(Some(region));
            }
        }
        book
    }

    pub fn source(&self, index: usize) -> Result<(Region, &str)> {
        if index >= self.count { return Err(Error::Reference); }
        let n = self.tables.partition_point(|(region, _)| region.base <= index);
        let &(region, table) = self.tables.get(n.checked_sub(1).ok_or(Error::Reference)?)
            .ok_or(Error::Reference)?;
        let local = index - region.base;
        let width = region.last.column + 1;
        let source = table.value(local / width, local % width).as_str()
            .and_then(|s| s.strip_prefix('=')).ok_or(Error::Syntax)?;
        Ok((region, source))
    }
}

/// Return the byte length of a complete tab prefix and its resolved region.
/// No paths, workbook IDs, formula strings or external names are interpreted.
pub(super) fn qualifier(tail: &str, names: &Names) -> Result<Option<(usize, Region)>> {
    let (length, key) = if tail.starts_with('\'') {
        let mut next = 1;
        loop {
            let end = next + tail[next..].find('\'').ok_or(Error::Reference)?;
            match tail.as_bytes().get(end + 1).copied() {
                Some(b'\'') => next = end + 2,
                Some(b'!') => break (end + 2, tab_key(&tail[1..end].replace("''", "'"))),
                _ => return Err(Error::Reference),
            }
        }
    } else {
        if !tail.starts_with(|c: char| c.is_alphabetic() || c == '_') { return Ok(None); }
        let Some(end) = tail.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '.') else {
            return Ok(None);
        };
        if tail.as_bytes()[end] != b'!' { return Ok(None); }
        (end + 1, tab_key(&tail[..end]))
    };
    let region = key.and_then(|key| names.get(&key).copied().flatten()).ok_or(Error::Reference)?;
    Ok(Some((length, region)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Preview;
    use super::super::super::{Operation, workbook::{MIME, table_id}};
    use serde_json::json;

    fn workbook(expression: &str, dependency: &str, last_name: &str) -> Sheets {
        let digest = "a".repeat(64);
        let id = |n| table_id("document", &digest, n);
        let doc = json!({
            "id":"document", "assets":[{"origin":"import","mediaType":MIME,"hash":digest}],
            "data":{"blocks":[
                {"type":"heading","runs":[{"text":"Main"}]},
                {"type":"table","id":id(1),"columns":["Result","Input"],"rows":[[expression,"10"]]},
                {"type":"heading","runs":[{"text":"Q1 O'"},{"text":"Brien"}]},
                {"type":"table","id":id(2),"columns":["X","Y"],"rows":[["1","2"],["3",dependency]]},
                {"type":"heading","runs":[{"text":last_name}]},
                {"type":"table","id":id(3),"columns":["Rate"],"rows":[["4"]]}
            ]}
        });
        Sheets::from_document(&doc).unwrap()
    }

    fn result(sheets: &Sheets, table: &Table) -> Result<f64> {
        Preview::with_sheets(table, Some(sheets)).result(Cell { row: 1, column: 0 }).unwrap()
    }

    #[test]
    fn source_rejects_an_index_past_the_workbook() {
        let sheets = workbook("=1", "5", "Rates");
        let book = Book::new(&sheets.0[0].1, Some(&sheets));
        assert!(matches!(book.source(book.count), Err(Error::Reference)));
        assert!(matches!(book.source(usize::MAX), Err(Error::Reference)));
    }

    #[test]
    fn workbook_fill_tracks_qualified_scalar_ranges_and_target_bounds() {
        use super::super::super::FormulaFill;
        let source = "=SUM('Q1 O''Brien'!A3+1,'Q1 O''Brien'!$A2:A$3)+Rates!$A2";
        let sheets = workbook(source, "5", "Rates");
        let table = &sheets.0[0].1;
        let range = table.select("A2:B2").unwrap();
        let edit = table.preview_workbook_fill(range, FormulaFill::Right, false, Some(&sheets)).unwrap();
        assert_eq!(edit.table().value(1, 1), "=SUM('Q1 O''Brien'!B3+1,'Q1 O''Brien'!$A2:B$3)+Rates!$A2");
        assert_eq!(table.value(1, 1), "10");
        assert!(table.preview_formula_fill(range, FormulaFill::Right, false).is_err());
        let narrow = workbook("=Rates!A2", "5", "Rates");
        let table = &narrow.0[0].1;
        assert!(table.preview_workbook_fill(range, FormulaFill::Right, false, Some(&narrow)).is_err());
    }

    #[test]
    fn addresses_use_the_target_width_and_pending_revision() {
        let sheets = workbook("=SUM('Q1 O''Brien'!$A2:B$3)+rates!A2", "=Rates!A2*2", "Rates");
        assert_eq!(result(&sheets, &sheets.0[0].1), Ok(18.));
        let sheets = workbook("='Q1 O''Brien'!B3", "=Main!B2", "Rates");
        let table = &sheets.0[0].1;
        let pending = table.preview(table.select("B2").unwrap(), Operation::Formula, "=3").unwrap();
        assert_eq!(result(&sheets, pending.table()), Ok(3.));
        assert_eq!(result(&sheets, table), Ok(10.));
    }

    #[test]
    fn cycle_ambiguous_missing_external_and_outside_targets_do_not_resolve() {
        let sheets = workbook("='Q1 O''Brien'!B3", "=Main!A2", "Rates");
        assert_eq!(result(&sheets, &sheets.0[0].1), Err(Error::Cycle));
        for expression in ["=Absent!A2", "=Rates!B2", "='[other.xlsx]Rates'!A2",
            "=[1]Rates!A2", "=SUM(Main!A2:Rates!A2)", "=SUM(A1:Main!A2)"] {
            let sheets = workbook(expression, "2", "Rates");
            assert_eq!(result(&sheets, &sheets.0[0].1), Err(Error::Reference));
        }
        let sheets = workbook("=Main!B2", "2", "MAIN");
        assert_eq!(result(&sheets, &sheets.0[0].1), Err(Error::Reference));
    }
}
