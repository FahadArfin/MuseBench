//! Drill into a reviewed page without changing the ledger or the list filters.
use super::*;

pub(super) fn match_label(row: &Value) -> &'static str {
    match row["transferMatch"].as_str() {
        Some("unique") => " · One reciprocal match",
        Some("ambiguous") => " · Ambiguous match",
        Some("unmatched") => " · No match found",
        _ => "",
    }
}

fn row_impact(row: &Value) -> &'static str {
    if row["pending"] == true {
        return "Pending entries do not count toward posted income, spending, or cash flow.";
    }
    match row["flow"].as_str() {
        Some("transfer") => "Transfers are excluded from income, spending, and cash flow, even when only one side is visible.",
        Some("refund") => "Refunds reduce spending in the month they post. They do not count as income.",
        Some("income") => "This entry counts toward posted income and cash flow.",
        _ => "This entry counts toward posted spending and cash flow.",
    }
}

fn context(kind: &str) -> &'static str {
    match kind {
        "transfers" => "Posted transfers on another account, in the same currency, for the exact opposite amount within three calendar days. A unique match must be the only candidate on both sides. Missing accounts or history can hide alternatives.",
        "refunds" => "Possible full refunds and purchases must have opposite amounts, the same account, merchant, and currency, and post within 90 days in purchase order. Partial refunds are excluded.",
        "duplicates" => "Other posted expenses with the same account, merchant spelling, date, currency, and amount. Repeated purchases can be legitimate.",
        _ => "Other entries for this merchant, account, and currency across all saved dates, newest first. Merchant names are compared without differences in case or spacing.",
    }
}

impl FinanceBrowse {
    pub(super) fn current_activity_page(
        &self,
        cx: &Context<OrdinaryStartupView>,
    ) -> Option<&Value> {
        if self.csv.active() { return None; }
        let page = self.activity.page.as_ref()?;
        (self.activity_source()?.matches(page)
            && page["offset"].as_u64()? == self.activity.offset as u64
            && self.activity_filter(cx)? == page["filter"])
            .then_some(page)
    }

    pub(super) fn match_controls(&self, f: &Filters, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let counts = self.current_activity_page(cx).map(|page| &page["matching"]);
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (id, label, matching) in [
            ("all", "All transfers", None),
            ("unique", "Unique candidates", Some("unique")),
            ("ambiguous", "Ambiguous", Some("ambiguous")),
            ("unmatched", "No match", Some("unmatched")),
        ] {
            let label = match (matching, counts) {
                (Some(key), Some(counts)) if counts[key].is_u64() => {
                    format!("{label} ({})", counts[key])
                }
                _ => label.to_owned(),
            };
            let scope = self.activity_scope(f, cx);
            buttons = buttons.child(
                Button::new(SharedString::from(format!("startup.finance.match.{id}")))
                    .label(label)
                    .on_activate(
                        f.matching == matching || self.busy || scope.is_none(),
                        cx.listener(move |this, _, w, cx| {
                            let finance = &mut this.finance;
                            if finance.busy || finance.csv.active() || !scope.as_ref().is_some_and(|scope| scope.current(finance, cx)) {
                                return;
                            }
                            if let Some(form) = &mut finance.activity.form {
                                if form.flow != "transfer" || form.status == "pending" { return; }
                                form.matching = matching;
                            }
                            finance.search_activity(w, cx);
                        }),
                    ),
            );
        }
        div().flex().flex_col().gap_2()
            .child(finance_text("startup.finance.match.title", Role::Heading, "Transfer review"))
            .child(finance_text(
                "startup.finance.match.explain", Role::Group,
                "Counts refer to posted, nonzero entries in this list. Each is compared with all saved accounts and dates, including outside the current filters. Both sides can appear in a count.",
            ))
            .child(buttons)
    }

    pub(super) fn open_transaction(
        &mut self,
        slot: usize,
        expected_id: &str,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.activity.detail.is_some() {
            return;
        }
        let Some(row) = self
            .current_activity_page(cx)
            .and_then(|p| p["rows"].as_array())
            .and_then(|r| r.get(slot))
        else {
            return;
        };
        let Some(id) = row["id"].as_str() else { return };
        if id != expected_id {
            return;
        }
        let kind = if row["transferMatch"].is_string() {
            "transfers"
        } else if row["flow"] == "refund" && row["pending"] == false {
            "refunds"
        } else {
            "history"
        };
        let request = json!({"slot":slot,"id":id,"kind":kind,"offset":0});
        self.activity.debounce = None;
        self.activity.pending_query = false;
        self.activity.detail = Some(request);
        self.load_activity(Page::Current, window, cx);
    }

    fn related_transactions(
        &mut self,
        kind: Option<&'static str>,
        direction: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen {
            return;
        }
        let Some(page) = self.current_activity_page(cx) else {
            return;
        };
        let mut request = page["filter"]["detail"].clone();
        if !request.is_object() || !page["detail"].is_object() {
            return;
        }
        request["compare"] = Value::Null;
        if let Some(kind) = kind {
            request["kind"] = json!(kind);
            request["offset"] = json!(0);
        } else if let Some(key) = direction {
            let Some(offset) = page["detail"][key].as_u64() else {
                return;
            };
            request["offset"] = json!(offset);
        } else {
            return;
        }
        self.activity.detail = Some(request);
        self.load_activity(Page::Current, window, cx);
    }

    fn compare_related(
        &mut self,
        expected_request: Value,
        slot: Option<usize>,
        fingerprint: Option<String>,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen {
            return;
        }
        let Some(page) = self.current_activity_page(cx) else { return };
        if page["filter"]["detail"] != expected_request || !page["detail"].is_object() {
            return;
        }
        let mut request = expected_request;
        match (slot, fingerprint) {
            (Some(slot), Some(fingerprint)) => {
                if page["detail"]["rows"].get(slot)
                    .and_then(|row| row["reviewFingerprint"].as_str()) != Some(fingerprint.as_str())
                {
                    return;
                }
                request["compare"] = json!({"slot":slot,"fingerprint":fingerprint});
            }
            (None, None) => request["compare"] = Value::Null,
            _ => return,
        }
        self.activity.detail = Some(request);
        self.load_activity(Page::Current, window, cx);
    }

    fn detail_row(&self, row: &Value) -> String {
        let id = row["accountId"].as_str().unwrap_or("");
        let account = self.activity_account_name(id);
        let field = |k: &str| row[k].as_str().unwrap_or("");
        let status = if row["pending"] == true {
            "Pending"
        } else {
            "Posted"
        };
        format!(
            "{} · {} · {account} · {} {} · {} · {} · {status}{}",
            field("date"),
            field("merchant"),
            field("formattedAmount"),
            field("currency"),
            field("category"),
            field("flow"),
            match_label(row)
        )
    }

    pub(super) fn transaction_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let direct = self
            .activity
            .detail
            .as_ref()
            .is_some_and(|r| r["direct"] == true);
        let mut panel = div().flex().flex_col().gap_2().child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    finance_text(
                        "startup.finance.detail.heading",
                        Role::Heading,
                        if self.activity.archived() {
                            "Archived transaction · Read only"
                        } else {
                            "Transaction review"
                        },
                    )
                    .text_lg(),
                )
                .child(
                    Button::new("startup.finance.detail.back")
                        .label(if direct {
                            "Back to archived statements"
                        } else {
                            "Back to filtered transactions"
                        })
                        .on_activate(
                            self.busy,
                            cx.listener(move |this, _, window, cx| {
                                if direct {
                                    this.finance.activity = Default::default();
                                    cx.notify();
                                    return;
                                }
                                this.finance.activity.detail = None;
                                this.finance.load_activity(Page::Current, window, cx);
                            }),
                        ),
                ),
        );
        if self.activity.reading {
            return panel.child(finance_text(
                "startup.finance.detail.reading",
                Role::Status,
                "Checking related transactions…",
            ));
        }
        if !self.activity.message.is_empty() {
            return panel.child(finance_text(
                "startup.finance.detail.status",
                Role::Status,
                self.activity.message.clone(),
            ));
        }
        let Some(page) = self.current_activity_page(cx) else {
            return panel.child(finance_text(
                "startup.finance.detail.unavailable",
                Role::Status,
                "The list has changed. Return to the transactions to review it again.",
            ));
        };
        let detail = &page["detail"];
        let selected = &detail["selected"];
        let kind = page["filter"]["detail"]["kind"].as_str().unwrap_or("");
        let flow = selected["flow"].as_str().unwrap_or("");
        let posted = selected["pending"] == false;
        let Some(rows) = detail["rows"].as_array() else {
            return panel;
        };
        panel = panel
            .child(finance_text(
                "startup.finance.detail.selected",
                Role::Heading,
                self.detail_row(selected),
            ))
            .child(finance_text(
                "startup.finance.detail.impact",
                Role::Group,
                row_impact(selected),
            ))
            .child(finance_text(
                "startup.finance.detail.totals",
                Role::Group,
                format!(
                    "This merchant on this account · All dates including this entry · {}",
                    super::currency_activity_text(&detail["merchantTotals"]),
                ),
            ));
        if let Some(account) = detail["importedAccount"]
            .as_str()
            .filter(|_| !self.activity.archived() && !self.read_only())
        {
            let account = account.to_owned();
            let row = selected.clone();
            panel = panel.child(
                Button::new("startup.finance.detail.correct")
                    .label("Edit category or transaction type")
                    .on_activate(
                        self.busy,
                        cx.listener(move |this, _, w, cx| {
                            if this.finance.current_activity_page(cx).is_some_and(|page| {
                                page["detail"]["selected"] == row
                                    && page["detail"]["importedAccount"] == account
                            }) {
                                this.finance.start_classification(
                                    row.clone(),
                                    account.clone(),
                                    w,
                                    cx,
                                );
                            }
                        }),
                    ),
            );
        }
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (name, label, available) in [
            (
                "transfers",
                "Other side of transfer",
                selected["transferMatch"].is_string(),
            ),
            ("history", "Merchant history", true),
            (
                "refunds",
                if flow == "refund" {
                    "Possible purchases"
                } else {
                    "Possible refunds"
                },
                posted && matches!(flow, "expense" | "refund"),
            ),
            (
                "duplicates",
                "Possible duplicates",
                posted && flow == "expense",
            ),
        ] {
            if !available {
                continue;
            }
            buttons = buttons.child(
                Button::new(SharedString::from(format!("startup.finance.detail.{name}")))
                    .label(format!("{label} ({})", detail[name]))
                    .on_activate(
                        name == kind,
                        cx.listener(move |this, _, w, cx| {
                            this.finance.related_transactions(Some(name), None, w, cx)
                        }),
                    ),
            );
        }
        panel = panel.child(buttons)
            .child(finance_text("startup.finance.detail.criteria", Role::Group, context(kind)))
            .child(finance_text("startup.finance.detail.readonly", Role::Group,
                "These comparisons are estimates. Reviewing them leaves all saved entries and totals unchanged."));
        if let Some(compared) = detail.get("comparison").filter(|v| v.is_object()) {
            let request = page["filter"]["detail"].clone();
            panel = panel.child(
                div().flex().flex_wrap().gap_3()
                    .child(div().flex().flex_col().gap_1()
                        .child(finance_text("startup.finance.compare.selected", Role::Heading, "Selected entry"))
                        .child(finance_text("startup.finance.compare.selected.details", Role::Group, self.detail_row(selected))))
                    .child(div().flex().flex_col().gap_1()
                        .child(finance_text("startup.finance.compare.related", Role::Heading, "Related entry"))
                        .child(finance_text("startup.finance.compare.related.details", Role::Group, self.detail_row(compared))))
            ).child(
                Button::new("startup.finance.compare.close").label("Close comparison")
                    .on_activate(self.busy, cx.listener(move |this, _, w, cx| {
                        this.finance.compare_related(request.clone(), None, None, w, cx);
                    }))
            );
        }
        if rows.is_empty() {
            return panel.child(finance_text(
                "startup.finance.detail.empty",
                Role::Status,
                "No other entries meet these criteria.",
            ));
        }
        let offset = detail["offset"].as_u64().unwrap_or(0) as usize;
        let mut paging = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .child(finance_text(
                "startup.finance.detail.range",
                Role::Status,
                format!(
                    "Related entries {}–{} of {}",
                    offset + 1,
                    offset + rows.len(),
                    detail["total"]
                ),
            ));
        for (name, label) in [
            ("previousOffset", "Previous related entries"),
            ("nextOffset", "Next related entries"),
        ] {
            if !detail[name].is_u64() {
                continue;
            }
            paging = paging.child(
                Button::new(SharedString::from(format!("startup.finance.detail.{name}")))
                    .label(label)
                    .on_activate(
                        false,
                        cx.listener(move |this, _, w, cx| {
                            this.finance.related_transactions(None, Some(name), w, cx)
                        }),
                    ),
            );
        }
        panel = panel.child(paging);
        for (i, row) in rows.iter().enumerate() {
            let delta = row["daysFromSelected"].as_i64().unwrap_or(0);
            let date = match delta {
                0 => "Same day".to_string(),
                1 => "1 day later".to_string(),
                -1 => "1 day earlier".to_string(),
                n if n < 0 => format!("{} days earlier", -n),
                n => format!("{n} days later"),
            };
            panel = panel.child(finance_text(
                format!("startup.finance.detail.related.{i}"),
                Role::Group,
                format!("{date} · {}", self.detail_row(row)),
            ));
            if let Some(fingerprint) = row["reviewFingerprint"].as_str() {
                let fingerprint = fingerprint.to_owned();
                let request = page["filter"]["detail"].clone();
                panel = panel.child(
                    Button::new(SharedString::from(format!("startup.finance.compare.open.{i}")))
                        .label(format!("Compare related entry {}", offset + i + 1))
                        .on_activate(self.busy, cx.listener(move |this, _, w, cx| {
                            this.finance.compare_related(request.clone(), Some(i), Some(fingerprint.clone()), w, cx);
                        }))
                );
            }
        }
        panel
    }
}
