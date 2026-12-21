//! Historical charges stay confined to the selected merchant, account and currency.
use super::*;
use chrono::{Months, NaiveDate};

fn month_range(month: &str, months: u32) -> Option<(String, String)> {
    let first = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").ok()?;
    let start = first
        .checked_sub_months(Months::new(months.checked_sub(1)?))?
        .to_string();
    let end = first
        .checked_add_months(Months::new(1))?
        .pred_opt()?
        .to_string();
    (start.len() == 10 && end.len() == 10).then_some((start, end))
}

impl FinanceBrowse {
    pub(super) fn recurring_range(
        &self,
        f: &Filters,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut presets = div().flex().flex_wrap().items_center().gap_2();
        let source = self.activity_source();
        let field_id = f.start.entity_id();
        for n in [0, 1, 3, 12] {
            let (start, end, label) = if n == 0 {
                (String::new(), String::new(), "All dates".to_owned())
            } else {
                let Some((start, end)) = month_range(&self.month, n) else {
                    continue;
                };
                let label = if n == 1 {
                    self.month.clone()
                } else {
                    format!("{n} months through {}", self.month)
                };
                (start, end, label)
            };
            let selected =
                f.start.read(cx).value().trim() == start && f.end.read(cx).value().trim() == end;
            presets = presets.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.recurring.dates.{n}"
                )))
                .label(label)
                .on_activate(
                    self.busy || selected,
                    cx.listener(move |this, _, w, cx| {
                        let finance = &mut this.finance;
                        if finance.activity_source() != source
                            || !finance
                                .activity
                                .form
                                .as_ref()
                                .is_some_and(|form| form.start.entity_id() == field_id)
                        {
                            return;
                        }
                        finance.set_recurring_range(&start, &end, w, cx);
                    }),
                ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(presets)
            .child(finance_text(
                "startup.finance.recurring.dateHint",
                Role::Group,
                "Dates include both endpoints. Leave a date blank for no limit.",
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(Input::new(&f.start).aria_label("Charge history from YYYY-MM-DD"))
                    .child(Input::new(&f.end).aria_label("Charge history through YYYY-MM-DD")),
            )
    }

    fn set_recurring_range(
        &mut self,
        start: &str,
        end: &str,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.csv.active() || self.activity.detail.is_some() {
            return;
        }
        let Some(form) = self
            .activity
            .form
            .as_ref()
            .filter(|f| f.focus.as_ref().is_some_and(|v| v["kind"] == "recurring"))
        else {
            return;
        };
        form.start
            .update(cx, |field, cx| field.set_value(start.to_owned(), w, cx));
        form.end
            .update(cx, |field, cx| field.set_value(end.to_owned(), w, cx));
        self.search_activity(w, cx);
    }

    pub(super) fn recurring_months(
        &self,
        page: &Value,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let history = &page["recurringHistory"];
        let mut panel = div().flex().flex_col().gap_2();
        let Some(rows) = history["rows"].as_array() else {
            return panel;
        };
        let offset = history["offset"].as_u64().unwrap_or_default();
        let count = history["monthCount"].as_u64().unwrap_or_default();
        let mut label = format!(
            "Months with matching charges {}–{} of {count}",
            offset + 1,
            offset + rows.len() as u64
        );
        if let (Some(low), Some(high)) = (
            history["shortestGap"].as_i64(),
            history["longestGap"].as_i64(),
        ) {
            let gap = if low == high {
                low.to_string()
            } else {
                format!("{low}–{high}")
            };
            label.push_str(&format!(
                " · {gap} {} between charges",
                if high == 1 && low == 1 { "day" } else { "days" }
            ));
        }
        panel = panel.child(finance_text(
            "startup.finance.recurring.months",
            Role::Heading,
            label,
        ));
        let mut lines = div().flex().flex_wrap().gap_2();
        for (i, row) in rows.iter().enumerate() {
            let Some(month) = row["month"].as_str() else {
                continue;
            };
            let Some((mut start, mut end)) = month_range(month, 1) else {
                continue;
            };
            // A partial month stays partial when drilling into its charges.
            if let Some(from) = page["filter"]["start"]
                .as_str()
                .filter(|s| *s > start.as_str())
            {
                start = from.to_owned();
            }
            if let Some(through) = page["filter"]["end"]
                .as_str()
                .filter(|s| !s.is_empty() && *s < end.as_str())
            {
                end = through.to_owned();
            }
            let charges = row["count"].as_u64().unwrap_or_default();
            let amount = row["cost"].as_str().unwrap_or("Unavailable");
            let label = format!(
                "{month} · {charges} {} · {amount}",
                if charges == 1 { "charge" } else { "charges" }
            );
            if count == 1 {
                lines = lines.child(finance_text(
                    "startup.finance.recurring.singleMonth",
                    Role::Group,
                    label,
                ));
                continue;
            }
            let filter = page["filter"].clone();
            let revision = page["revision"].clone();
            lines = lines.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.recurring.month.{i}"
                )))
                .label(label)
                .on_activate(
                    self.busy,
                    cx.listener(move |this, _, w, cx| {
                        let finance = &mut this.finance;
                        if finance
                            .current_activity_page(cx)
                            .is_some_and(|p| p["filter"] == filter && p["revision"] == revision)
                        {
                            finance.set_recurring_range(&start, &end, w, cx);
                        }
                    }),
                ),
            );
        }
        panel = panel.child(lines);
        for (id, label, key) in [
            ("newer", "Newer months", "previousOffset"),
            ("older", "Older months", "nextOffset"),
        ] {
            let Some(next) = history[key].as_u64() else {
                continue;
            };
            let filter = page["filter"].clone();
            let revision = page["revision"].clone();
            panel = panel.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.recurring.{id}"
                )))
                .label(label)
                .on_activate(
                    self.busy,
                    cx.listener(move |this, _, w, cx| {
                        let finance = &mut this.finance;
                        if finance.busy
                            || finance.requires_reopen
                            || !finance.current_activity_page(cx).is_some_and(|p| {
                                p["filter"] == filter
                                    && p["revision"] == revision
                                    && p["recurringHistory"][key] == next
                            })
                        {
                            return;
                        }
                        if let Some(focus) = finance
                            .activity
                            .form
                            .as_mut()
                            .and_then(|f| f.focus.as_mut())
                        {
                            focus["periodOffset"] = json!(next);
                            finance.load_activity(Page::Current, w, cx);
                        }
                    }),
                ),
            );
        }
        panel
    }
}
