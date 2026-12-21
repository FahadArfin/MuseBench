use super::{finance_heading, finance_metric, finance_metric_card, finance_tab_button, finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::accessibility::DirectButtonActivation;
use chrono::{Months, NaiveDate, Utc};
use gpui_kit::{
    component::{
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        ActiveTheme as _,
    },
    *,
};
use musebench_core::finance::ordinary_example::FinanceExampleWorkspace;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Overview,
    Transactions,
    Recurring,
    Forecast,
    Budgets,
    Accounts,
}
pub(super) struct ExampleView {
    data: FinanceExampleWorkspace,
    tab: Tab,
    search: Entity<InputState>,
    question: Entity<InputState>,
    category_filter: Option<String>,
    account: String,
    category: Entity<InputState>,
    amount: Entity<InputState>,
    answer: String,
    forecast_topic: &'static str,
    forecast_offset: usize,
    message: String,
    _changes: Vec<Subscription>,
}
impl FinanceBrowse {
    pub(super) fn explore_example(
        &mut self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy {
            return;
        }
        let Ok(data) = FinanceExampleWorkspace::new(&Utc::now().date_naive().to_string()) else {
            return;
        };
        let mut field = |hint| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let search = field("Merchant or category");
        let category = field("Category");
        let amount = field("Monthly amount");
        category.update(cx, |v, cx| v.set_value("Groceries".to_owned(), window, cx));
        let question = cx.new(|cx| InputState::new(window, cx)
            .placeholder("What bills are coming up next week?")
            .validate(|s, _| s.encode_utf16().count() <= 500 && !s.contains('\0')));
        let mut changes: Vec<Subscription> = [&search, &category, &amount]
            .into_iter()
            .map(|field| {
                cx.subscribe_in(field, window, |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        if let Some(view) = &mut this.finance.example {
                            view.message.clear();
                        }
                        cx.notify();
                    }
                })
            })
            .collect();
        let question_id = question.entity_id();
        changes.push(cx.subscribe_in(&question, window, move |this, _, event, w, cx| {
            let Some(e) = this.finance.example.as_mut().filter(|e| e.question.entity_id() == question_id)
                else { return };
            match event {
                InputEvent::Change => {
                    e.answer.clear();
                    cx.notify();
                }
                InputEvent::PressEnter { secondary: false, shift: false } => e.answer_local(w, cx),
                _ => (),
            }
        }));
        self.example = Some(ExampleView {
            data,
            tab: Tab::Overview,
            search,
            question,
            category_filter: None,
            account: String::new(),
            category,
            amount,
            answer: String::new(),
            forecast_topic: "forecast-30",
            forecast_offset: 0,
            message: String::new(),
            _changes: changes,
        });
        cx.notify();
    }
}
impl ExampleView {
    fn answer_local(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.question.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) {
            return;
        }
        let text = self.question.read(cx).value();
        if text.trim().is_empty() { return; }
        let topic = super::insights::route(&text);
        self.answer.clear();
        if musebench_core::finance::ordinary_forecast::horizon(topic).is_some() {
            self.show_forecast(topic, 0);
        } else {
            self.answer = self.data.question(topic)
                .unwrap_or_else(|| "This answer is unavailable for the current example month.".into());
        }
        cx.notify();
    }

    fn transactions_button(&self, id: &'static str, index: usize, category: Option<String>,
        account: String, label: String, cx: &mut Context<OrdinaryStartupView>) -> Div
    {
        let owner = self.search.entity_id();
        div().child(Button::new((id, index)).label(label)
            .on_activate(false, cx.listener(move |this, _, window, cx| {
                let Some(e) = this.finance.example.as_mut().filter(|e| e.search.entity_id() == owner)
                    else { return };
                if e.search.update(cx, |field, cx| field.marked_text_range(window, cx).is_some()) {
                    return;
                }
                e.search.update(cx, |field, cx| field.set_value(String::new(), window, cx));
                e.category_filter = category.clone();
                e.account = account.clone();
                e.tab = Tab::Transactions;
                cx.notify();
            })))
    }

    pub(super) fn show_forecast(&mut self, topic: &'static str, offset: usize) {
        self.forecast_topic = topic;
        self.forecast_offset = offset;
        self.tab = Tab::Forecast;
    }
    pub(super) fn show_month(&mut self, value:&str)->bool {
        if self.data.select_month(value).is_err() {return false;}
        self.answer.clear();self.message.clear();true
    }
    pub(super) fn render(&self, period:&super::period::MonthEntry, spending:&super::spending::Selection, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div()
            .w_full().min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div().w_full().flex().flex_wrap().items_center().justify_between().gap_2().pb_3()
                    .border_b_1().border_color(cx.theme().border)
                    .child(div().flex_1().min_w(px(180.)).flex().flex_col().gap_1()
                        .child(finance_text("startup.finance.example.title", Role::Heading,
                            "Sample portfolio")
                            .text_size(px(23.)).font_weight(FontWeight::SEMIBOLD))
                        .child(finance_text("startup.finance.example.scope", Role::Group,
                            "Fictional accounts · Resets on exit")
                            .text_size(px(13.)).text_color(cx.theme().muted_foreground)))
                    .child(Button::new("startup.finance.example.leave").ghost().compact()
                        .label("Return to my Finance view")
                        .on_activate(false, cx.listener(|this, _, _, cx| {
                            this.finance.example = None;
                            cx.notify();
                        }))),
            );
        let mut tabs = div().id("startup.finance.example.navigation").role(Role::Group)
            .aria_label("Example Finance sections").flex().flex_wrap().gap_1()
            .border_b_1().border_color(cx.theme().border).pb_2();
        for (i, (section, label)) in [
            (Tab::Overview, "Overview"),
            (Tab::Transactions, "Transactions"),
            (Tab::Recurring, "Recurring"),
            (Tab::Budgets, "Budgets"),
            (Tab::Accounts, "Accounts"),
            (Tab::Forecast, "Upcoming charges"),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(
                finance_tab_button(Button::new(SharedString::from(format!(
                    "startup.finance.example.tab.{i}"
                ))), self.tab == section, cx)
                .label(label)
                .on_activate(
                    self.tab == section,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(e) = &mut this.finance.example {
                            e.tab = section;
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        panel = panel.child(tabs);
        let month = self.data.month();
        let mut dates = div().w_full().flex().flex_wrap().items_center().gap_1().child(finance_text(
            "startup.finance.example.month",
            Role::Group,
            format!("{month} · USD"),
        ).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).pr_2());
        if let Ok(d) = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d") {
            for (id, label, next) in [
                (
                    "prev",
                    "Previous month",
                    d.checked_sub_months(Months::new(1)),
                ),
                (
                    "next",
                    "Next month",
                    d.checked_add_months(Months::new(1)),
                ),
            ] {
                if let Some(next) = next {
                    let target = next.format("%Y-%m").to_string();
                    dates = dates.child(
                        Button::new(SharedString::from(format!("startup.finance.example.{id}")))
                            .ghost().compact()
                            .label(label)
                            .on_activate(
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(e) = &mut this.finance.example {
                                        if e.data.select_month(&target).is_ok() {
                                            e.answer.clear();
                                            e.message.clear();
                                        }
                                    }
                                    cx.notify();
                                }),
                            ),
                    );
                }
            }
        }
        panel = panel.child(dates.child(period.render(month,super::period::Destination::Example,false,cx)));
        let report = self.data.overview();
        match self.tab {
            Tab::Overview => {

                let mut metrics = div().id("startup.finance.example.overview.heading").role(Role::Group).aria_label("Overview").w_full().flex().flex_wrap().gap_2();
                for (key, label) in [
                    ("netWorth", "Net worth"),
                    ("spending", "Spending"),
                    ("income", "Income"),
                    ("cashFlow", "Cash flow"),
                    ("pending", "Pending"),
                ] {
                    metrics = metrics.child(finance_metric_card(cx).child(finance_metric(
                        format!("startup.finance.example.amount.{key}"),
                        label, report["formatted"][key].as_str().unwrap_or("Unavailable"), cx,
                    )));
                }
                panel = panel.child(metrics);
                if let Some(comparison) = super::design::spending_comparison(report, cx) {
                    panel = panel.child(comparison);
                }
                panel = panel.child(crate::ordinary_code_view::saved_report_details(report, Some(&mut |index, date| {
                    if date == month { return div(); }
                    let target = date.to_owned();
                    let owner = self.search.entity_id();
                    div().child(Button::new(("startup.finance.example.history.open", index))
                        .ghost().compact().label("View").accessibility_label(format!("View example {date}"))
                        .on_activate(period.editing(), cx.listener(move |this, _, _, cx| {
                            if this.finance.period.editing() { return; }
                            if let Some(example) = this.finance.example.as_mut()
                                .filter(|e| e.tab == Tab::Overview && e.search.entity_id() == owner)
                            {
                                if example.show_month(&target) { cx.notify(); }
                            }
                        })))
                })));
                if let Some(cards) = self.data.spending_cards() {
                    panel = panel.child(spending.render(&cards, true, cx));
                }
                panel=panel.child(finance_heading("startup.finance.example.category.heading","Spending by category",cx));
                for (i, c) in report["categories"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let Some(name) = c["category"].as_str() else { continue };
                    panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                        .child(super::period::category_row("startup.finance.example.category",i,c,report))
                        .child(self.transactions_button("startup.finance.example.category.view", i,
                            Some(name.to_owned()), String::new(), format!("View {name} transactions"), cx)));
                }
            }
            Tab::Recurring => {
                panel = panel.child(crate::ordinary_code_view::saved_report_details(report, None))
            }
            Tab::Forecast => {
                panel = if let Some(data) = self.data.forecast(self.forecast_topic, self.forecast_offset) {
                    super::forecast::calendar(panel, &data, self.data.accounts(), true, cx)
                } else {
                    panel.child(finance_text("startup.finance.example.forecast.none", Role::Status,
                        "A calendar could not be calculated for these example records."))
                };
            }
            Tab::Accounts => {
                for (i, a) in self.data.accounts().iter().enumerate() {
                    panel = panel.child(finance_text(
                        format!("startup.finance.example.account.{i}"),
                        Role::Group,
                        format!(
                            "{} ··{} · {} · {}",
                            a["name"].as_str().unwrap_or(""),
                            a["mask"].as_str().unwrap_or(""),
                            a["type"].as_str().unwrap_or(""),
                            FinanceExampleWorkspace::money(a["balanceMinor"].as_i64().unwrap_or(0))
                        ),
                    ));
                    if let (Some(id), Some(name)) = (a["id"].as_str(), a["name"].as_str()) {
                        panel = panel.child(self.transactions_button("startup.finance.example.account.view", i,
                            None, id.to_owned(), format!("View {name} transactions"), cx));
                    }
                }
            }
            Tab::Transactions => {
                if let Some(name) = &self.category_filter {
                    panel = panel.child(Button::new("startup.finance.example.category.clear")
                        .label(format!("Clear category filter · {name}"))
                        .on_activate(false, cx.listener(|this, _, _, cx| {
                            if let Some(e) = &mut this.finance.example {
                                e.category_filter = None;
                                cx.notify();
                            }
                        })));
                }
                panel =
                    panel.child(Input::new(&self.search).aria_label("Search example transactions"));
                let mut accounts = div().flex().flex_wrap().gap_2().child(
                    Button::new("startup.finance.example.filter.all")
                        .label("All example accounts")
                        .on_activate(
                            self.account.is_empty(),
                            cx.listener(|this, _, _, cx| {
                                if let Some(e) = &mut this.finance.example {
                                    e.account.clear();
                                }
                                cx.notify();
                            }),
                        ),
                );
                for (i, a) in self.data.accounts().iter().enumerate() {
                    let id = a["id"].as_str().unwrap_or("").to_owned();
                    accounts = accounts.child(
                        Button::new(SharedString::from(format!(
                            "startup.finance.example.filter.{i}"
                        )))
                        .label(a["name"].as_str().unwrap_or("").to_owned())
                        .on_activate(
                            self.account == id,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(e) = &mut this.finance.example {
                                    e.account = id.clone();
                                }
                                cx.notify();
                            }),
                        ),
                    );
                }
                let mut rows = self.data.transactions(&self.search.read(cx).value(), &self.account);
                if let Some(category) = &self.category_filter {
                    rows.retain(|row| row["category"].as_str() == Some(category.as_str()));
                }
                panel = panel.child(accounts).child(finance_text(
                    "startup.finance.example.count",
                    Role::Group,
                    format!("{} example transactions", rows.len()),
                ));
                for (i, r) in rows.into_iter().enumerate() {
                    let amount = r["amountMinor"].as_i64().unwrap_or(0);
                    let account = self
                        .data
                        .accounts()
                        .iter()
                        .find(|a| a["id"] == r["accountId"])
                        .and_then(|a| a["name"].as_str())
                        .unwrap_or("");
                    panel = panel.child(finance_text(
                        format!("startup.finance.example.row.{i}"),
                        Role::Group,
                        format!(
                            "{} · {} · {account} · {} · {} · {}{}",
                            r["date"].as_str().unwrap_or(""),
                            r["merchant"].as_str().unwrap_or(""),
                            r["category"].as_str().unwrap_or(""),
                            r["flow"].as_str().unwrap_or(""),
                            if amount < 0 { "+" } else { "−" },
                            FinanceExampleWorkspace::money(amount.abs())
                        ),
                    ));
                }
            }
            Tab::Budgets => {
                panel = panel
                    .child(Input::new(&self.category).aria_label("Example budget category"))
                    .child(Input::new(&self.amount).aria_label("Example monthly budget amount"))
                    .child(
                        Button::new("startup.finance.example.budget.save")
                            .label("Save example budget")
                            .on_activate(
                                false,
                                cx.listener(|this, _, window, cx| {
                                    let Some(e) = &mut this.finance.example else {
                                        return;
                                    };
                                    if [&e.category, &e.amount].into_iter().any(|i| {
                                        i.update(cx, |field, cx| {
                                            field.marked_text_range(window, cx).is_some()
                                        })
                                    }) {
                                        return;
                                    }
                                    let category = e.category.read(cx).value().to_string();
                                    let amount = e.amount.read(cx).value().to_string();
                                    e.message = match e.data.set_budget(&category, &amount) {
                                        Ok(()) => format!("Saved the fictional {category} budget."),
                                        Err(err) => err.message,
                                    };
                                    cx.notify();
                                }),
                            ),
                    );
                for (i, r) in self.data.budgets().iter().enumerate() {
                    let mut label = format!(
                        "{} · {} spent · target {}",
                        r["category"].as_str().unwrap_or(""),
                        r["spent"].as_str().unwrap_or(""),
                        r["target"].as_str().unwrap_or("none")
                    );
                    if let Some(over) = r["over"].as_str() {
                        label.push_str(&format!(" · {over} over target"));
                    }
                    let Some(name) = r["category"].as_str().map(str::to_owned) else { continue };
                    let id = self.category.entity_id();
                    panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                        .child(finance_text(
                            format!("startup.finance.example.budget.row.{i}"),
                            Role::Group,
                            label,
                        ))
                        .child(self.transactions_button("startup.finance.example.budget.view", i,
                            Some(name.clone()), String::new(), format!("Review {name} transactions"), cx))
                        .child(Button::new(SharedString::from(format!("startup.finance.example.budget.use.{i}")))
                            .label(format!("Use {name}"))
                            .on_activate(self.category.read(cx).value().as_ref() == name.as_str(),
                                cx.listener(move |this, _, window, cx| {
                                    let Some(e) = this.finance.example.as_mut().filter(|e|
                                        e.tab == Tab::Budgets && e.category.entity_id() == id
                                    ) else { return };
                                    if e.category.update(cx, |f, cx| f.marked_text_range(window, cx).is_some()) {
                                        return;
                                    }
                                    e.category.update(cx, |f, cx| f.set_value(name.clone(), window, cx));
                                    e.message.clear();
                                    cx.notify();
                                }))));
                }
            }
        }
        let mut questions = div().flex().flex_wrap().gap_2();
        for (topic, label) in [
            ("spending", "Example spending summary"),
            ("recurring", "Example recurring bills"),
            ("duplicates", "Example possible duplicate charges"),
            ("balances", "Example account balances"),
        ] {
            questions = questions.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.example.{topic}"
                )))
                .label(label)
                .on_activate(
                    false,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(e) = &mut this.finance.example {
                            e.answer = e.data.question(topic).unwrap_or_default();
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        let question_id = self.question.entity_id();
        panel = panel.child(questions)
            .child("Questions here use fictional records only and stay on this device.")
            .child(Input::new(&self.question).aria_label("Ask about example finances"))
            .child(Button::new("startup.finance.example.question.submit")
                .label("Answer from example data")
                .on_activate(self.question.read(cx).value().trim().is_empty(),
                    cx.listener(move |this, _, w, cx| {
                        if let Some(e) = this.finance.example.as_mut().filter(|e| e.question.entity_id() == question_id) {
                            e.answer_local(w, cx);
                        }
                    })));
        if !self.answer.is_empty() {
            panel = panel.child(finance_text(
                "startup.finance.example.answer",
                Role::Group,
                self.answer.clone(),
            ));
        }
        if !self.message.is_empty() {
            panel = panel.child(finance_text(
                "startup.finance.example.status",
                Role::Group,
                self.message.clone(),
            ));
        }
        panel
    }
}
