//! Shared rendering for personal and explicitly selected fictional records.
use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::accessibility::DirectButtonActivation;
use gpui_kit::{component::button::Button, *};
use musebench_core::finance::ordinary_forecast::PAGE_SIZE;
use serde_json::{json, Value};

const WINDOWS: [(&str, &str); 4] = [
    ("forecast-7", "7 days"),
    ("forecast-30", "30 days"),
    ("forecast-90", "90 days"),
    ("forecast-review", "Needs review"),
];

pub(super) fn account_name(accounts: &[Value], id: &str) -> String {
    let Some(index) = accounts.iter().position(|account| account["id"] == id) else {
        return "Unknown account".into();
    };
    let name = accounts[index]["name"].as_str().filter(|s| !s.is_empty()).unwrap_or("Account");
    if accounts.iter().any(|row| row["id"] != id && row["name"] == name) {
        format!("{name} (account {})", index + 1)
    } else {
        name.to_owned()
    }
}

fn navigate(
    finance: &mut FinanceBrowse,
    example: bool,
    topic: &'static str,
    offset: usize,
    cx: &mut Context<OrdinaryStartupView>,
) {
    if example {
        if let Some(workspace) = &mut finance.example {
            workspace.show_forecast(topic, offset);
            cx.notify();
        }
    } else if finance.example.is_none() {
        finance.open_forecast(topic, offset, cx);
    }
}

fn status(row: &Value) -> String {
    match row["issue"].as_str() {
        Some("future") => "The last posted charge has a future date. Check the source dates.".into(),
        Some("pending") => format!(
            "Possible pending matches near this estimate · {}. Check for a posted charge before including it.",
            row["pendingMatches"]),
        Some("past") => "The estimate has passed. Check for newer records before assuming it is still recurring.".into(),
        _ => match row["daysAway"].as_i64() {
            Some(0) => "Estimated today".into(),
            Some(1) => "Estimated tomorrow".into(),
            Some(days) => format!("Estimated in {days} days"),
            None => "Timing unavailable".into(),
        },
    }
}

fn page_bounds(total: u64, offset: u64, count: usize) -> Option<(usize, usize, usize)> {
    let total = usize::try_from(total).ok()?;
    let offset = usize::try_from(offset).ok()?;
    let end = offset.checked_add(count)?;
    (count <= PAGE_SIZE && end <= total && (total == 0 && offset == 0 || total > 0 && offset < total && count > 0)).then_some((total, offset, end))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn forecast_page_bounds_reject_invalid_ranges() {
    assert_eq!(page_bounds(9, 8, 1), Some((9, 8, 9)));
    assert_eq!(page_bounds(9, 8, 2), None);
    assert_eq!(page_bounds(u64::MAX, u64::MAX, 0), None);
    assert_eq!(page_bounds(9, u64::MAX, 1), None);
    assert_eq!(page_bounds(100, 0, PAGE_SIZE + 1), None);
}

pub(super) fn calendar(
    mut panel: Div,
    data: &Value,
    accounts: &[Value],
    example: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let key = |part: &str| {
        let surface = if example { "example.forecast" } else { "forecast" };
        format!("startup.finance.{surface}.{part}")
    };
    let field = |k: &str| data[k].as_str().unwrap_or("Unavailable");
    let Some((topic, _)) = WINDOWS.into_iter().find(|&(topic, _)| data["topic"] == topic)
    else {
        return panel.child(finance_text(key("unavailable"), Role::Status, "Calendar unavailable."));
    };
    let reviewing = topic == "forecast-review";
    let mut controls = div().flex().flex_wrap().gap_2();
    for (window, label) in WINDOWS {
        let title = if window == "forecast-review" {
            format!("{label} ({})", data["review"])
        } else {
            label.to_owned()
        };
        controls = controls.child(
            Button::new(SharedString::from(key(window)))
                .label(title)
                .on_activate(window == topic, cx.listener(move |this, _, _, cx| {
                    navigate(&mut this.finance, example, window, 0, cx);
                })),
        );
    }
    let scope = if reviewing {
        format!("{} · Estimates excluded from every window · As of {} UTC", field("currency"), field("today"))
    } else {
        format!("{} · {} through {} · Including today UTC", field("currency"), field("today"), field("through"))
    };
    panel = panel.child(controls)
        .child(finance_text(key("scope"), Role::Heading, scope))
        .child(finance_text(key("method"), Role::Group,
            "Estimates use at least three comparable posted expenses at the same merchant on one account. The calendar repeats the latest amount weekly or monthly across the selected days, independent of the spending month. Actual dates and amounts may differ."));
    if let (Some(oldest), Some(latest)) = (data["oldest"].as_str(), data["latest"].as_str()) {
        panel = panel.child(finance_text(key("coverage"), Role::Group, format!(
            "{} posted entries from {oldest} through {latest}. Missing dates or accounts can hide charges.", data["posted"])));
    } else {
        panel = panel.child(finance_text(key("coverage"), Role::Status,
            "No posted history through today is available in this currency."));
    }
    let Some(rows) = data["rows"].as_array() else {
        return panel.child(finance_text(key("unavailable"), Role::Status, "Calendar page unavailable."));
    };
    let Some((total, offset, end)) = data["total"].as_u64().zip(data["offset"].as_u64())
        .and_then(|(total, offset)| page_bounds(total, offset, rows.len())) else {
        return panel.child(finance_text(key("unavailable"), Role::Status, "Calendar page unavailable."));
    };
    if reviewing {
        panel = panel.child(finance_text(key("review"), Role::Group,
            "Past estimates, future-dated records and possible pending matches are set aside. A pending match uses the same account, merchant and currency within three days of the first estimate. A match does not confirm payment."));
    } else {
        panel = panel.child(finance_text(key("patterns"), Role::Status, format!(
            "{} patterns detected · {} in this window · {} start later · {} need review",
            data["patterns"], data["included"], data["outside"], data["review"])));
        if total > 0 {
            panel = panel.child(finance_text(key("amount"), Role::Heading, format!(
                "Estimated charges · {} · {total} occurrences", field("amount"))).text_lg());
            let mut months = div().flex().flex_wrap().gap_3();
            for (i, month) in data["months"].as_array().into_iter().flatten().enumerate() {
                months = months.child(finance_text(key(&format!("month.{i}")), Role::Group,
                    format!("{} · {} charges · {}", month["month"].as_str().unwrap_or(""),
                        month["count"], month["amount"].as_str().unwrap_or("Amount unavailable"))));
            }
            panel = panel.child(months).child(finance_text(key("limits"), Role::Group,
                "Month totals cover only the selected days. These estimates exclude unconfirmed patterns and do not change posted spending, balances or budgets."));
        }
    }
    if total == 0 {
        let note = if reviewing {
            "No detected patterns are set aside for review."
        } else if data["patterns"] == 0 {
            "There is insufficient comparable history to estimate recurring charges."
        } else {
            "No estimates fall inside this window after exclusions. Other charges may still occur."
        };
        return panel.child(finance_text(key("empty"), Role::Status, note));
    }
    for (i, row) in rows.iter().enumerate() {
        let id = row["accountId"].as_str().unwrap_or("");
        let name = account_name(accounts, id);
        let merchant = row["merchant"].as_str().unwrap_or("Unknown merchant");
        let day = row["date"].as_str().unwrap_or("Date unavailable");
        let value = row["amount"].as_str().unwrap_or("Amount unavailable");
        let cadence = row["cadence"].as_str().unwrap_or("");
        let estimate = if reviewing { "Excluded estimate" } else if row["first"] == true { "Next estimate" } else { "Projected repeat" };
        let mut line = format!("{name} · {cadence} · {} observations · Last posted {}", row["occurrences"],
            row["latestDate"].as_str().unwrap_or("date unavailable"));
        if let Some(change) = row["change"].as_i64().filter(|&n| n != 0) {
            let direction = if change > 0 { "Up" } else { "Down" };
            line.push_str(&format!(" · {direction} {} from {}",
                row["difference"].as_str().unwrap_or("an unknown amount"),
                row["previous"].as_str().unwrap_or("the previous charge")));
        }
        panel = panel.child(finance_text(key(&format!("row.{i}")), Role::Heading,
                format!("{day} · {merchant} · {value} · {estimate}")))
            .child(finance_text(key(&format!("detail.{i}")), Role::Group, line))
            .child(finance_text(key(&format!("status.{i}")), Role::Group, status(row)));
        if example || id.is_empty() { continue; }
        let account = id.to_owned();
        let currency = field("currency").to_owned();
        let focus = json!({"kind":"recurring","merchant":merchant});
        let mut actions = div().flex().flex_wrap().gap_2().child(
            Button::new(SharedString::from(key(&format!("history.{i}"))))
                .label("Review posted charges")
                .on_activate(false, cx.listener(move |this, _, w, cx| {
                    if this.finance.example.is_none() {
                        this.finance.open_scoped_activity(false, currency.clone(), account.clone(), Some(focus.clone()), w, cx);
                    }
                })),
        );
        if row["issue"] == "pending" {
            let account = id.to_owned();
            let currency = field("currency").to_owned();
            let pending = json!({"kind":"pendingEstimate","merchant":merchant,"date":day});
            actions = actions.child(
                Button::new(SharedString::from(key(&format!("account.{i}"))))
                    .label("Check pending matches")
                    .on_activate(false, cx.listener(move |this, _, w, cx| {
                        if this.finance.example.is_none() {
                            this.finance.open_scoped_activity(false, currency.clone(), account.clone(), Some(pending.clone()), w, cx);
                        }
                    })),
            );
        }
        panel = panel.child(actions);
    }
    let mut pages = div().flex().flex_wrap().items_center().gap_2()
        .child(finance_text(key("range"), Role::Status, format!("{}–{end} of {total}", offset + 1)));
    for (id, label, target) in [
        ("first", "First", 0),
        ("previous", "Previous", offset.saturating_sub(PAGE_SIZE)),
        ("next", "Next", end),
        ("last", "Last", (total - 1) / PAGE_SIZE * PAGE_SIZE),
    ] {
        pages = pages.child(Button::new(SharedString::from(key(id)))
            .label(label)
            .on_activate(target == offset || target >= total, cx.listener(move |this, _, _, cx| {
                navigate(&mut this.finance, example, topic, target, cx);
            })));
    }
    panel.child(pages)
}
