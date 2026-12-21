//! A structural edit has one undo boundary even when formulas in other
//! imported worksheets point into the edited row or column.
use super::{
    Cell, Controls, Edit, Operation, Selection, Table, formula, structure,
    workbook::{self, Sheets},
};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct RelatedFormula {
    pub sheet: String,
    pub cell: Cell,
    pub before: String,
    pub after: String,
}

#[derive(Debug)]
pub(super) struct Changes {
    original: Sheets,
    preview: Sheets,
    related: Vec<RelatedFormula>,
}

impl Changes {
    pub(super) fn permitted(&self, page: &Controls) -> bool {
        page.document
            .as_ref()
            .and_then(|d| d.sheets.as_ref())
            .is_some_and(|s| s.0 == self.original.0)
    }

    // Work's outer revision guard also covers the document and source asset.
    // Verify every participating block and heading before replacing any block.
    pub(super) fn replace_related(&self, data: &mut Value, active: &str) -> Option<()> {
        let blocks = data["blocks"].as_array_mut()?;
        let mut replacements = Vec::new();
        for ((name, old), (_, next)) in self.original.0.iter().zip(self.preview.0.iter()) {
            let mut matching = blocks
                .iter()
                .enumerate()
                .filter(|(_, b)| b["id"] == old.id());
            let (index, block) = matching.next()?;
            if matching.next().is_some()
                || block != old.block.as_ref()
                || workbook::heading(blocks, index) != *name
            {
                return None;
            }
            if old.id() != active && !Arc::ptr_eq(&next.block, &old.block) {
                replacements.push((index, next));
            }
        }
        for (index, next) in replacements {
            blocks[index] = (*next.block).clone();
        }
        Some(())
    }
}

impl Edit {
    pub fn related_formulas(&self) -> &[RelatedFormula] {
        self.tracked.as_ref().map_or(&[], |c| c.related.as_slice())
    }
    pub fn preview_sheets(&self) -> Option<&Sheets> {
        self.tracked.as_ref().map(|c| &c.preview)
    }
}

impl Table {
    pub fn preview_workbook_tracking(
        &self,
        selection: Selection,
        operation: Operation,
        sheets: Option<&Sheets>,
    ) -> Result<Edit, &'static str> {
        let Some(sheets) = sheets.filter(|s| s.contains(self)) else {
            return self.preview_tracking(selection, operation);
        };
        if !sheets.0.iter().any(|(_, t)| t == self) {
            return Err("Reopen the workbook before tracking formulas.");
        }
        let axis =
            structure::Axis::new(operation, selection).ok_or("Choose a row or column edit.")?;
        let mut edit = self.preview(selection, operation, "")?;
        let scope = formula::FillScope::new(self, sheets);
        let mut adjusted = Vec::new();
        let mut related = Vec::new();
        let mut remaining = formula::MAX_SOURCE_BYTES;
        let mut count = 0;
        let mut preview = sheets.0.to_vec();
        for (index, (name, sheet)) in preview.iter_mut().enumerate() {
            let active = sheet.id() == self.id();
            // References still use the original grid until every shift succeeds.
            let last = sheet.all().end;
            if active {
                *sheet = edit.after.clone();
            }
            count += sheet.height() * sheet.width();
            if count > 100_000 {
                return Err("The edited workbook exceeds 100,000 cells.");
            }
            let mut updates = Vec::new();
            for r in 1..sheet.height() {
                for c in 0..sheet.width() {
                    let Some(raw) = sheet.value(r, c).as_str().filter(|s| s.starts_with('='))
                    else {
                        continue;
                    };
                    if !active && !raw.contains('!') {
                        continue;
                    }
                    remaining = remaining
                        .checked_sub(raw.len())
                        .ok_or("Too much formula text to track in this workbook.")?;
                    let parsed = formula::SharedFormula::scoped_structure(&raw[1..], Cell::default(), last, Some(&scope), active)
                        .map_err(|_| "A worksheet formula could not be resolved. Check sheet names and references before tracking.")?;
                    let next = parsed.restructured(axis)
                        .ok_or("This change removes a referenced cell or splits a worksheet range. Review the formulas first.")?;
                    if next == raw[1..] {
                        continue;
                    }
                    let cell = Cell { row: r, column: c };
                    let after = format!("={next}");
                    if active {
                        adjusted.push(cell);
                    } else {
                        related.push(RelatedFormula {
                            sheet: name
                                .clone()
                                .unwrap_or_else(|| format!("Worksheet {}", index + 1)),
                            cell,
                            before: raw.to_owned(),
                            after: after.clone(),
                        });
                    }
                    updates.push((cell, after));
                }
            }
            if !updates.is_empty() {
                let block = Arc::make_mut(&mut sheet.block);
                for (cell, value) in updates {
                    block["rows"][cell.row - 1][cell.column] = Value::String(value);
                }
            }
            if active {
                edit.after = sheet.clone();
            }
        }
        edit.review_cells = Some(adjusted);
        edit.tracked = Some(Arc::new(Changes {
            original: sheets.clone(),
            preview: Sheets(preview.into()),
            related,
        }));
        Ok(edit)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        WorkContext,
        workbook::{MIME, table_id},
    };
    use super::*;
    use serde_json::json;

    fn book(reference: &str) -> (Value, Sheets) {
        let digest = "a".repeat(64);
        let doc = json!({"id":"doc","assets":[{"mediaType":MIME,"origin":"import","hash":digest}],
        "data":{"page":{"width":612,"height":792,"marginTop":36,"marginRight":36,"marginBottom":36,
            "marginLeft":36,"header":"","footer":"","pageNumbers":false},
            "blocks":[
                {"id":"h1","type":"heading","level":1,"runs":[{"text":"Inputs"}]},
                {"id":table_id("doc",&digest,1),"type":"table","columns":["X","Y"],
                    "rows":[["4","=Other!A2+A3"],["8",""]]},
                {"id":"h2","type":"heading","level":1,"runs":[{"text":"Other"}]},
                {"id":table_id("doc",&digest,2),"type":"table","columns":["Value","Formula"],
                    "rows":[["5",reference],["20","=A3"]] }
            ]}});
        (doc["data"].clone(), Sheets::from_document(&doc).unwrap())
    }
    fn context() -> WorkContext {
        WorkContext {
            now: String::new(),
            ids: Vec::new(),
            next_id: 0,
        }
    }

    #[test]
    fn workbook_structure_rewrites_only_target_sheet_and_applies_together() {
        let (mut data, sheets) = book("=SUM(Inputs!$A$2:Inputs!A3)+A2");
        let grid = &sheets.0[0].1;
        let edit = grid
            .preview_workbook_tracking(
                grid.select("3:3").unwrap(),
                Operation::InsertRows,
                Some(&sheets),
            )
            .unwrap();
        assert_eq!(edit.table().value(1, 1), "=Other!A2+A4");
        assert_eq!(edit.related_formulas().len(), 1);
        assert_eq!(
            edit.related_formulas()[0].after,
            "=SUM(Inputs!$A$2:Inputs!A4)+A2"
        );
        let preview = edit.preview_sheets().unwrap();
        let values = formula::Preview::with_sheets(&preview.0[1].1, Some(preview));
        assert_eq!(values.result(Cell { row: 1, column: 1 }), Some(Ok(17.)));
        edit.apply("document", &mut data, &mut context()).unwrap();
        assert_eq!(data["blocks"][1]["rows"][2][0], "8");
        assert_eq!(
            data["blocks"][3]["rows"][0][1],
            "=SUM(Inputs!$A$2:Inputs!A4)+A2"
        );
        assert_eq!(data["blocks"][3]["rows"][1][1], "=A3");
        assert_eq!(sheets.0[1].1.value(1, 1), "=SUM(Inputs!$A$2:Inputs!A3)+A2");
    }
    #[test]
    fn workbook_structure_stale_or_unresolved_dependencies_never_partially_apply() {
        let (data, sheets) = book("='Inputs'!$A3+A3");
        let grid = &sheets.0[0].1;
        assert!(
            grid.preview_workbook_tracking(
                grid.select("3:3").unwrap(),
                Operation::DeleteRows,
                Some(&sheets)
            )
            .is_err()
        );
        let edit = grid
            .preview_workbook_tracking(
                grid.select("A:A").unwrap(),
                Operation::InsertColumns,
                Some(&sheets),
            )
            .unwrap();
        assert_eq!(edit.related_formulas()[0].after, "='Inputs'!$B3+A3");
        for i in [0, 3] {
            let mut stale = data.clone();
            if i == 0 {
                stale["blocks"][0]["runs"][0]["text"] = json!("Changed");
            } else {
                stale["blocks"][3]["rows"][1][0] = json!("Changed");
            }
            let before = stale.clone();
            assert!(edit.apply("document", &mut stale, &mut context()).is_none());
            assert_eq!(stale, before);
        }
        let (_, bad) = book("='[other.xlsx]Inputs'!A3");
        assert!(
            grid.preview_workbook_tracking(
                grid.select("3:3").unwrap(),
                Operation::InsertRows,
                Some(&bad)
            )
            .is_err()
        );
    }
}
