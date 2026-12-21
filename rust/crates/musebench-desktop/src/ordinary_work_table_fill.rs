//! Explicit formula fills keep the normal text-fill shortcuts intact. The
//! review cursor is independent of the saved selection and edit cursor.
use super::*;

impl Grid {
    pub(super) fn inspect_fill(&mut self, command: Command) {
        if let Some(cells) = self.pending.as_ref()
            .filter(|edit| edit.formula_changes().is_none()).and_then(Edit::review_cells) {
            if let Command::InspectFill(pos) = command {
                if let Some(&at) = cells.get(pos) {
                    self.fill_position = pos;
                    self.origin = Self::page_origin(at);
                }
            }
            return;
        }
        let Some(changes) = self.pending.as_ref().and_then(Edit::formula_changes) else {
            return;
        };
        let count = changes.cells.len();
        let start = (self.fill_position + 1).min(count);
        let mut following = (start..count).chain(0..start);
        let position = match command {
            Command::InspectFill(position) => Some(position),
            Command::NextReplacement => following.find(|&i| !self.source.is_empty_cell(changes.cells[i])),
            Command::NextFillError => following.find(|&i| {
                self.calculation.as_ref().and_then(|calc| calc.result(changes.cells[i]))
                    .is_some_and(|value| value.is_err())
            }),
            _ => return,
        };
        if let Some(i) = position.filter(|&i| i < count) {
            self.fill_position = i;
            self.origin = Self::page_origin(changes.cells[i]);
        } else if matches!(command, Command::NextFillError) {
            self.message = Some("The formula errors are outside the changed cells.".into());
        }
    }

    pub(super) fn fill_controls(
        &self,
        table: &Table,
        range: Selection,
        busy: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut tools = div().flex().flex_wrap().items_center().gap_2();
        for (id, direction) in [
            ("work.table.formulas-down", FormulaFill::Down),
            ("work.table.formulas-right", FormulaFill::Right),
            ("work.table.formulas-up", FormulaFill::Up),
            ("work.table.formulas-left", FormulaFill::Left),
            ("work.table.formulas-rectangle", FormulaFill::Rectangle),
        ] {
            let operation = Operation::FillFormula(direction);
            tools = tools.child(self.button(
                id,
                operation.label(),
                Command::Preview(operation),
                busy || !table.allows(range, operation),
                cx,
            ));
        }
        let help = if range.start.row == 0 {
            "Select data cells below row 1. Include the source formula and the cells to fill."
        } else if range.start == range.end {
            "Extend the selection from a formula to the cells to fill. Choose a rectangle to fill both rows and columns from its top-left cell."
        } else {
            "Down and up use formulas from the top or bottom row. Right and left use the first or last column. Every source cell must contain a formula."
        };
        let mode = if self.fill_empty_only {
            "Formula fills keep existing values, formulas and spaces."
        } else {
            "Formula fills can replace existing cells. Review the changes before saving."
        };
        let toggle = self.button(
            "work.table.formulas-empty-only", "Fill empty cells only",
            Command::ToggleEmptyFill, busy, cx,
        ).selected(self.fill_empty_only);
        div().flex().flex_col().gap_1().child(tools)
            .child(div().flex().flex_wrap().items_center().gap_2().text_sm().child(toggle).child(mode))
            .child(div().text_sm().child(help))
            .child(div().text_sm().child(
                "A2 shifts with the destination. $A2 locks column A, A$2 locks row 2 and $A$2 stays fixed. Ctrl+Shift+D fills down and Ctrl+Shift+R fills right.",
            ))
    }

    pub(super) fn fill_review(
        &self,
        edit: &Edit,
        busy: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let panel = div().flex().flex_col().gap_1();
        let Operation::FillFormula(direction) = edit.operation() else {
            return panel;
        };
        let Some(changes) = edit.formula_changes() else {
            return panel;
        };
        let index = self.fill_position;
        let Some(&target) = changes.cells.get(index) else {
            return panel;
        };
        let count = changes.cells.len();
        let seed = direction.source(edit.selection(), target);
        let old = self.source.text(target);
        let previous = if old.is_empty() {
            "Blank".to_owned()
        } else {
            let mut shown = old.chars().take(200).collect::<String>();
            if shown.len() < old.len() {
                shown.push('…');
            }
            format!("{shown:?}")
        };
        // Show line breaks as escapes so multiline formulas cannot push the
        // navigation controls thousands of lines below the current change.
        let source = self.source.text(seed);
        let after = edit.table().text(target);
        let mut change = format!(
            "Change {} of {count} · {} → {}\nSource  {}\nBefore  {previous}\nAfter  {}",
            index + 1,
            seed.address(),
            target.address(),
            source.escape_debug(),
            after.escape_debug()
        );
        if let Some(calc) = &self.calculation {
            if let Some(result) = calc.display(target) {
                change.push_str(&format!("\nResult  {result}"));
                if let Some(Err(problem)) = calc.result(target) {
                    change.push_str("  ");
                    change.push_str(problem.message());
                }
            }
        }
        let mut navigation = div().flex().flex_wrap().gap_1();
        for (id, label, position) in [
            ("work.table.fill-first", "First change", 0),
            (
                "work.table.fill-prev",
                "Previous change",
                index.saturating_sub(1),
            ),
            (
                "work.table.fill-next",
                "Next change",
                (index + 1).min(count - 1),
            ),
            ("work.table.fill-last", "Last change", count - 1),
        ] {
            navigation = navigation.child(self.button(
                id,
                label,
                Command::InspectFill(position),
                busy || index == position,
                cx,
            ));
        }
        if changes.replaced > 0 {
            navigation = navigation.child(self.button(
                "work.table.fill-replacement", "Next replacement", Command::NextReplacement,
                busy || (changes.replaced == 1 && !self.source.is_empty_cell(target)), cx,
            ));
        }
        if self.calculation.as_ref().is_some_and(|calc| calc.counts().1 > 0) {
            navigation = navigation.child(self.button(
                "work.table.fill-error", "Next fill error", Command::NextFillError, busy, cx,
            ));
        }
        panel.child(div().id("work.table.fill-review").role(Role::Status)
                .aria_label(change.clone()).child(change))
            .child(navigation)
            .child(div().text_sm().child(
                "Choose a marked cell or use the arrow keys. Home and End jump to the first and last change. Saving stores formulas in Work. New formulas in imported workbooks export as text.",
            ))
    }
}
