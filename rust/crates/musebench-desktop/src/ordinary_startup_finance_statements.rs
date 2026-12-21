use super::*;

fn count(value: &Value, name: &str) -> String {
    let n = value.as_u64().unwrap_or_default();
    format!("{n} {name}{}", if n == 1 { "" } else { "s" })
}

fn statement_money(minor: &Value, code: &str, missing: &str) -> String {
    let amount = display_money(minor, code).unwrap_or_else(|| missing.to_string());
    with_currency(amount, code)
}

fn with_currency(amount: String, code: &str) -> String {
    if code.is_empty() || amount.contains(code) {
        amount
    } else {
        format!("{amount} {code}")
    }
}

// A disconnected import retains the original institution, pending states and timestamps.
// These pages share the existing pager and never issue a provider operation.
pub(super) fn header(
    mut panel: Div,
    kind: Table,
    data: Option<&Value>,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    panel = panel.child(finance_text(
        "startup.finance.statements.scope",
        Role::Group,
        "Disconnected statements · read-only snapshots from the original device.",
    ));
    if let Some(data) = data {
        let counts = &data["counts"];
        panel = panel.child(finance_text(
            "startup.finance.statements.counts",
            Role::Group,
            format!(
                "{} · {} · {}",
                count(&counts["sourceCount"], "source"),
                count(&counts["accountCount"], "account"),
                count(&counts["transactionCount"], "transaction")
            ),
        ));
        let mut tabs = div().flex().flex_wrap().gap_2();
        for (id, label, destination) in [
            (
                "startup.finance.statements.sources",
                "Institutions",
                Table::ArchivedSources,
            ),
            (
                "startup.finance.statements.balances",
                "Archived balances",
                Table::ArchivedAccounts,
            ),
            (
                "startup.finance.statements.transactions",
                "Archived transactions",
                Table::ArchivedTransactions,
            ),
            (
                "startup.finance.statements.currencies",
                "Totals by currency",
                Table::ArchivedCurrencies,
            ),
        ] {
            tabs = tabs.child(Button::new(id).label(label).on_activate(
                kind == destination,
                cx.listener(move |this, _, _, cx| this.finance.open_table(destination, 0, cx)),
            ));
        }
        panel = panel.child(tabs);
        if counts["transactionCount"].as_u64().is_some_and(|n| n > 0) {
            let code = match kind {
                Table::ArchivedCurrency(code) => {
                    std::str::from_utf8(&code).unwrap_or_default().to_owned()
                }
                _ => String::new(),
            };
            panel = panel.child(
                Button::new("startup.finance.statements.search")
                    .label(if code.is_empty() {
                        "Search archived transactions".to_owned()
                    } else {
                        format!("Search {code} statements")
                    })
                    .on_activate(
                        false,
                        cx.listener(move |this, _, w, cx| {
                            this.finance.open_statement_activity(
                                code.clone(),
                                String::new(),
                                w,
                                cx,
                            );
                        }),
                    ),
            );
        }
        match kind {
            Table::ArchivedCurrencies => {
                panel = panel.child(finance_text(
                    "startup.finance.statements.totals.scope", Role::Group,
                    "All saved dates · Each balance and transaction uses its own currency. Only known balances contribute to the difference. Cash flow excludes pending transactions and transfers.",
                ));
            }
            Table::ArchivedCurrency(code) => {
                panel = panel.child(finance_text(
                    "startup.finance.statements.totals.code",
                    Role::Group,
                    format!(
                        "{} · All saved dates · Newest first",
                        std::str::from_utf8(&code).unwrap_or("")
                    ),
                ));
            }
            _ => (),
        }
    }
    panel
}
pub(super) fn rows(
    mut panel: Div,
    data: &[Value],
    kind: Table,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut last_source = None;
    for (i, entry) in data.iter().enumerate() {
        if kind == Table::ArchivedCurrencies {
            let currency = entry["currency"].as_str().unwrap_or("");
            let Ok(code) = <[u8; 3]>::try_from(currency.as_bytes()) else {
                continue;
            };
            if entry["accountCount"].as_u64().is_some_and(|n| n > 0) {
                let mut summary = format!(
                    "{currency} · {} · {}",
                    count(&entry["accountCount"], "account"),
                    count(&entry["unknownBalances"], "unknown balance")
                );
                let balances = &entry["balances"];
                if balances.is_object() {
                    summary.push_str(&format!(
                        " · Known assets {} · Debt {} · Difference {}",
                        balances["assets"].as_str().unwrap_or("Unavailable"),
                        balances["debt"].as_str().unwrap_or("Unavailable"),
                        balances["difference"].as_str().unwrap_or("Unavailable")
                    ));
                }
                panel = panel.child(finance_text(
                    format!("startup.finance.statements.totals.balances.{i}"),
                    Role::Group,
                    summary,
                ));
            }
            if entry["transactionCount"].as_u64().is_some_and(|n| n > 0) {
                panel = panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            finance_text(
                                format!("startup.finance.statements.totals.activity.{i}"),
                                Role::Group,
                                super::super::activity::currency_activity_text(entry),
                            )
                            .flex_1()
                            .min_w_0(),
                        )
                        .child(
                            Button::new(SharedString::from(format!(
                                "startup.finance.statements.totals.review.{i}"
                            )))
                            .label(format!("Review {currency} transactions"))
                            .on_activate(
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.finance
                                        .open_table(Table::ArchivedCurrency(code), 0, cx)
                                }),
                            ),
                        ),
                );
            }
            continue;
        }
        let source = &entry["source"];
        let account = &entry["account"];
        if last_source != source["id"].as_str() {
            last_source = source["id"].as_str();
            let time = source["lastSync"]
                .as_str()
                .map(|at| format!("Last synced {at}"))
                .unwrap_or_else(|| "No sync time saved".into());
            panel = panel.child(finance_text(
                format!("startup.finance.statements.source.{i}"),
                Role::Heading,
                format!("{} · {time}", source["institution"].as_str().unwrap_or("")),
            ));
        }
        if kind == Table::ArchivedSources {
            panel = panel.child(finance_text(
                format!("startup.finance.statements.inventory.{i}"),
                Role::Group,
                format!(
                    "{} · {}",
                    count(&entry["accountCount"], "saved account"),
                    count(&entry["transactionCount"], "saved transaction")
                ),
            ));
            continue;
        }
        let mut label = account["name"].as_str().unwrap_or("").to_owned();
        if let Some(mask) = account["mask"].as_str().filter(|s| !s.is_empty()) {
            label.push_str(&format!(" ··{mask}"));
        }
        if matches!(
            kind,
            Table::ArchivedTransactions | Table::ArchivedCurrency(_)
        ) {
            let transaction = &entry["transaction"];
            let code = transaction["currency"].as_str().unwrap_or("");
            let amount = transaction["amountMinor"]
                .as_i64()
                .and_then(|value| OrdinaryCurrency::for_code(code)?.format_transaction(value))
                .map(|amount| with_currency(amount, code))
                .unwrap_or_else(|| "Amount unavailable".to_owned());
            label = format!(
                "{} · {} · {label} · {amount} · {} · {} · {}",
                transaction["date"].as_str().unwrap_or(""),
                transaction["merchant"].as_str().unwrap_or(""),
                transaction["category"].as_str().unwrap_or(""),
                transaction["flow"].as_str().unwrap_or(""),
                if transaction["pending"] == true {
                    "Pending"
                } else {
                    "Posted"
                }
            );
        } else {
            let code = account["currency"].as_str().unwrap_or("");
            let balance = statement_money(&account["balanceMinor"], code, "Balance unknown");
            label.push_str(&format!(
                " · {} · {balance}",
                account["type"].as_str().unwrap_or("")
            ));
            if let Some(at) = account["balanceAt"].as_str() {
                label.push_str(&format!(" · Balance at {at}"));
            }
        }
        panel = panel.child(finance_text(
            format!("startup.finance.statements.row.{i}"),
            Role::Group,
            label,
        ));
        if matches!(
            kind,
            Table::ArchivedTransactions | Table::ArchivedCurrency(_)
        ) {
            let row = entry["transaction"].clone();
            panel = panel.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.statements.entry.review.{i}"
                )))
                .label("Review archived transaction")
                .on_activate(
                    false,
                    cx.listener(move |this, _, w, cx| {
                        if this.finance.table.as_ref().is_some_and(|t| {
                            t.kind == kind
                                && t.data
                                    .as_ref()
                                    .is_some_and(|p| p["rows"][i]["transaction"] == row)
                        }) {
                            this.finance.open_statement_entry(&row, w, cx);
                        }
                    }),
                ),
            );
        } else if kind == Table::ArchivedAccounts {
            if let Some(account) = account["id"].as_str().map(str::to_owned) {
                panel = panel.child(
                    Button::new(SharedString::from(format!(
                        "startup.finance.statements.account.review.{i}"
                    )))
                    .label("Review this account across currencies")
                    .on_activate(
                        false,
                        cx.listener(move |this, _, w, cx| {
                            this.finance.open_statement_activity(
                                String::new(),
                                account.clone(),
                                w,
                                cx,
                            );
                        }),
                    ),
                );
            }
        }
    }
    panel
}
