//! On-demand category lookup for the native monthly budget editor.
use super::*;

impl FinanceBrowse {
    fn find_budget_categories(
        &mut self,
        mode: &str,
        offset: usize,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.read_only() || self.example.is_some() {
            return;
        }
        let Some((revision, month, code)) = self.report_scope() else {
            return;
        };
        let Some(form) = &self.insights.form else {
            return;
        };
        if form.search.update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
        {
            return;
        }
        let id = form.search.entity_id();
        let query = form.search.read(cx).value().to_string();
        let mode = mode.to_owned();
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.insights.message.clear();
        let generation = self.generation;
        let job = cx.background_executor().spawn(async move {
            let result = owner.reader().budget_selection(
                revision,
                &month,
                &code,
                &Utc::now().date_naive().to_string(),
                offset,
                Some((&query, &mode)),
            );
            (owner, result, query, mode, month, code)
        });
        cx.spawn(async move |this, cx| {
            let (owner, result, query, mode, month, code) = job.await;
            let _ = this.update(cx, |this, cx| {
                let finance = &mut this.finance;
                if finance.generation != generation {
                    return;
                }
                finance.owner = Some(owner);
                finance.busy = false;
                cx.notify();
                if finance.read_only()
                    || finance.example.is_some()
                    || finance.report_scope() != Some((revision, month.clone(), code.clone()))
                {
                    return;
                }
                let Some(form) = finance.insights.form.as_mut().filter(|f| {
                    f.search.entity_id() == id
                        && f.search.read(cx).value().as_ref() == query.as_str()
                }) else {
                    return;
                };
                form.choices = None;
                match result {
                    Ok(Some(page)) if choice_page_matches(&page, revision, &month, &code, &query)
                        && page["offset"] == offset
                        && page["choice"]["mode"] == mode => {
                        form.choices = Some(page);
                    }
                    Err(FinancePublicationError::Stale) => {
                        finance.insights.review = None;
                        finance.insights.message = "The saved records changed. Refresh Finance before reviewing a budget.".into();
                        finance.insights.message_dismissible = false;
                    }
                    _ => {
                        finance.insights.message = "The category list could not be read. You can still enter a category by name.".into();
                        finance.insights.message_dismissible = true;
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn current_budget_choices(&self, cx: &Context<OrdinaryStartupView>) -> Option<&Value> {
        if self.example.is_some() || self.read_only() || self.requires_reopen {
            return None;
        }
        let form = self.insights.form.as_ref()?;
        let page = form.choices.as_ref()?;
        let (revision, month, code) = self.report_scope()?;
        let query = form.search.read(cx).value();
        choice_page_matches(page, revision, &month, &code, query.as_ref()).then_some(page)
    }

    pub(super) fn budget_choices(
        &self,
        form: &BudgetForm,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_1().child(
            Input::new(&form.search)
                .aria_label("Search existing budget categories")
                .disabled(self.busy),
        );
        let page = self.current_budget_choices(cx);
        let field_id = form.category.entity_id();
        let mut filters = div().flex().flex_wrap().gap_2();
        for (mode, label) in [
            (
                "all",
                if page.is_some() {
                    "All matches"
                } else {
                    "Find categories"
                },
            ),
            ("targeted", "With targets"),
            ("untargeted", "Without targets"),
            ("over", "Over target"),
        ] {
            if page.is_none() && mode != "all" {
                continue;
            }
            filters = filters.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.budget.find.{mode}"
                )))
                .label(label)
                .on_activate(
                    self.busy || page.is_some_and(|p| p["choice"]["mode"] == mode),
                    cx.listener(move |this, _, w, cx| {
                        if this
                            .finance
                            .insights
                            .form
                            .as_ref()
                            .is_some_and(|f| f.category.entity_id() == field_id)
                        {
                            this.finance.find_budget_categories(mode, 0, w, cx);
                        }
                    }),
                ),
            );
        }
        let Some(page) = page else {
            return panel.child(filters).child(finance_text("startup.finance.budget.find.help",Role::Group,
                "Search by name or leave the search blank to browse. Your budget category and amount stay unchanged while browsing."));
        };
        filters = filters.child(
            Button::new("startup.finance.budget.find.close")
                .label("Hide matches")
                .on_activate(
                    self.busy,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(f) = this
                            .finance
                            .insights
                            .form
                            .as_mut()
                            .filter(|f| f.category.entity_id() == field_id)
                        {
                            f.choices = None;
                            cx.notify();
                        }
                    }),
                ),
        );
        panel = panel.child(filters);
        let Some(rows) = page["rows"].as_array().filter(|r| !r.is_empty()) else {
            return panel.child(finance_text(
                "startup.finance.budget.find.empty",
                Role::Status,
                "No matching categories. Change the search or enter a new category.",
            ));
        };
        let start = page["offset"].as_u64().unwrap_or_default();
        let Some(currency) = page["currency"]
            .as_str()
            .and_then(OrdinaryCurrency::for_code)
        else {
            return panel;
        };
        panel = panel.child(finance_text(
            "startup.finance.budget.find.range",
            Role::Status,
            format!(
                "{} · Categories {}–{} of {} · Choosing a name keeps your entered amount.",
                self.month,
                start + 1,
                start + rows.len() as u64,
                page["total"]
            ),
        ));
        for (i, row) in rows.iter().enumerate() {
            let Some(name) = row["category"].as_str().map(str::to_owned) else {
                continue;
            };
            let Some(spent) = row["spentMinor"].as_i64().map(i128::from) else {
                continue;
            };
            let target = match row["targetMinor"].as_i64().map(i128::from) {
                Some(n) if spent > n => format!(
                    "Target {} · {} over",
                    currency.format_total(n),
                    currency.format_total(spent - n)
                ),
                Some(n) => format!("Target {}", currency.format_total(n)),
                None => "No target".to_owned(),
            };
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new(SharedString::from(format!(
                            "startup.finance.budget.find.pick.{i}"
                        )))
                        .label(format!("Use {name}"))
                        .on_activate(
                            self.busy,
                            cx.listener(move |this, _, w, cx| {
                                let finance = &mut this.finance;
                                if finance.busy
                                    || finance.requires_reopen
                                    || finance.read_only()
                                    || !finance
                                        .current_budget_choices(cx)
                                        .is_some_and(|p| p["rows"][i]["category"] == name)
                                {
                                    return;
                                }
                                let Some(f) = finance
                                    .insights
                                    .form
                                    .as_mut()
                                    .filter(|f| f.category.entity_id() == field_id)
                                else {
                                    return;
                                };
                                if f.category.update(cx, |field, cx| {
                                    field.marked_text_range(w, cx).is_some()
                                }) {
                                    return;
                                }
                                f.category
                                    .update(cx, |field, cx| field.set_value(name.clone(), w, cx));
                                finance.insights.review = None;
                                finance.insights.message.clear();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(finance_text(
                        format!("startup.finance.budget.find.detail.{i}"),
                        Role::Group,
                        format!("{} spent · {target}", currency.format_total(spent)),
                    )),
            );
        }
        let mut pages = div().flex().flex_wrap().gap_2();
        for (key, label) in [
            ("previousOffset", "Previous categories"),
            ("nextOffset", "Next categories"),
        ] {
            let Some(offset) = page[key].as_u64().and_then(|n| usize::try_from(n).ok()) else {
                continue;
            };
            let choice = page["choice"].clone();
            pages = pages.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.budget.find.{key}"
                )))
                .label(label)
                .on_activate(
                    self.busy,
                    cx.listener(move |this, _, w, cx| {
                        let f = &mut this.finance;
                        if f.insights
                            .form
                            .as_ref()
                            .is_some_and(|form| form.category.entity_id() == field_id)
                            && f.current_budget_choices(cx)
                                .is_some_and(|p| p["choice"] == choice && p[key] == offset)
                        {
                            if let Some(mode) = choice["mode"].as_str() {
                                f.find_budget_categories(mode, offset, w, cx);
                            }
                        }
                    }),
                ),
            );
        }
        panel.child(pages)
    }
}

// The picker is scoped to its search and ledger, independently of the editable
// category and amount. A late result cannot replace a newer search.
fn choice_page_matches(page: &Value, revision: i64, month: &str, code: &str, query: &str) -> bool {
    page["revision"] == revision
        && page["currency"] == code
        && page["month"] == month
        && page["choice"]["query"].as_str() == Some(query)
}

#[cfg(test)]
mod choice_page_tests {
    use super::choice_page_matches;
    use serde_json::json;

    #[::core::prelude::v1::test]
    fn budget_choice_pages_bind_search_and_ledger() {
        let pages = [
            json!({"revision": 7, "month": "2026-11", "currency": "USD",
                "choice": {"query": "home", "mode": "all"}, "offset": 0,
                "rows": [{"category": "Home"}]}),
            json!({"revision": 7, "month": "2026-11", "currency": "USD",
                "choice": {"query": "home", "mode": "all"}, "offset": 8,
                "rows": [{"category": "Home repairs"}]}),
        ];
        for page in pages {
            assert!(choice_page_matches(&page, 7, "2026-11", "USD", "home"));
            assert!(!choice_page_matches(&page, 7, "2026-11", "USD", "food"));
            assert!(!choice_page_matches(&page, 8, "2026-11", "USD", "home"));
            assert!(!choice_page_matches(&page, 7, "2026-12", "USD", "home"));
            assert!(!choice_page_matches(&page, 7, "2026-11", "EUR", "home"));
        }
    }
}
