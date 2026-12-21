use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::accessibility::DirectButtonActivation;
use chrono::Utc;
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use musebench_platform::ordinary_profile::FinancePublicationError;
use serde_json::Value;
use std::sync::Arc;
#[path = "ordinary_startup_finance_budget_picker.rs"]
mod budget_picker;

struct BudgetForm {
    search: Entity<InputState>,
    category: Entity<InputState>,
    amount: Entity<InputState>,
    choices: Option<Value>,
    _edits: Vec<Subscription>,
}
// Text stays in this native input. Only an enumerated report name goes to
// the local reader. The separately consented Muse form is never populated.
pub(super) fn route(text: &str) -> &'static str {
    let query = text.to_ascii_lowercase();
    let words = query.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty()).collect::<Vec<_>>();
    let calendar = words.iter().any(|word| matches!(*word, "forecast" | "upcoming"))
        || words.windows(2).any(|pair| matches!(pair, ["due", "soon"] | ["next", "week" | "bill" | "bills"]
            | ["coming", "up"] | ["scheduled", "charges"]))
        || words.windows(3).any(|phrase| matches!(phrase, ["next", "7" | "30" | "90", "days"]));
    if calendar {
        if words.windows(2).any(|pair| matches!(pair, ["90", "day" | "days"])) { "forecast-90" }
        else if words.windows(2).any(|pair| matches!(pair, ["next", "week"] | ["7", "day" | "days"])) { "forecast-7" }
        else { "forecast-30" }
    } else {
        musebench_core::finance::question::question_topic(text)
    }
}

fn destination(topic: &str) -> &'static str {
    match topic {
        "forecast-7" => "7-day calendar",
        "forecast-30" => "30-day calendar",
        "forecast-90" => "90-day calendar",
        "recurring" => "recurring patterns",
        "duplicates" => "possible duplicates",
        "balances" => "account balances",
        _ => "spending summary",
    }
}

#[derive(Default)]
pub(super) struct Insights {
    form: Option<BudgetForm>,
    review: Option<Arc<Value>>,
    answer: Option<String>,
    answer_topic: Option<&'static str>,
    local: Option<(Entity<InputState>, Subscription)>,
    question_generation: u64,
    message: String,
    message_dismissible: bool,
}
impl Insights {
    fn clear_answer(&mut self) {
        self.question_generation = self.question_generation.wrapping_add(1);
        self.answer = None;
        self.answer_topic = None;
    }
    pub(super) fn invalidate_reader(&mut self) {
        self.review = None;
        if let Some(form) = &mut self.form {
            form.choices = None;
        }
        self.clear_answer();
        self.message.clear();
    }
    pub(super) fn reset(&mut self) {
        self.invalidate_reader();
        self.local = None;
    }
}
fn budget_review_matches(review: &Value, remove: bool, category: &str, amount: &str,
    scope: &(i64, String, String)) -> bool {
    let current = &review["current"];
    current["category"] == category && current["revision"] == scope.0
        && current["month"] == scope.1 && current["currency"] == scope.2
        && if remove {
            review["action"] == "remove" && (current["budgetMinor"].is_i64()
                || review["legacyNullTarget"] == true && current["budgetMinor"].is_null())
        } else {
            review["action"] != "remove" && review["amount"] == amount
        }
}

impl FinanceBrowse {
    fn local_input(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.example.is_some() { return; }
        self.insights.clear_answer();
        if self.insights.local.take().is_none() {
            let input = cx.new(|cx| InputState::new(w, cx)
                .placeholder("What recurring charges do I have?")
                .validate(|value, _| value.encode_utf16().count() <= 500 && !value.contains('\0')));
            let edits = cx.subscribe_in(&input, w, |this, _, event, window, cx| {
                match event {
                    InputEvent::Change => {
                        this.finance.insights.clear_answer();
                        cx.notify();
                    }
                    InputEvent::PressEnter { secondary: false, shift: false } => {
                        this.finance.submit_local(window, cx);
                    }
                    _ => (),
                }
            });
            self.insights.local = Some((input, edits));
        }
        cx.notify();
    }

    fn submit_local(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.example.is_some() || self.table.is_some()
            || self.activity.opened() || self.correction.active()
        {
            return;
        }
        let Some((input, _)) = &self.insights.local else { return };
        if input.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) { return; }
        let text = input.read(cx).value();
        if text.trim().is_empty() { return; }
        let topic = route(&text);
        if musebench_core::finance::ordinary_forecast::horizon(topic).is_some() {
            self.insights.clear_answer();
            self.open_forecast(topic, 0, cx);
        } else {
            self.ask_finance(topic, cx);
        }
    }

    pub(super) fn report_scope(&self) -> Option<(i64, String, String)> {
        Some((
            self.state.as_ref()?.get("revision")?.as_i64()?,
            self.month.clone(),
            self.currency.clone()?,
        ))
    }
    fn ask_finance(&mut self, topic: &'static str, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.requires_reopen || self.example.is_some() {
            return;
        }
        if self.activity.opened() && !self.activity_questions_ready(cx)
            || self.table.as_ref().is_some_and(|t| t.archived()) || self.correction.active() {
            return;
        }
        let Some((revision, month, currency)) = self.report_scope() else {
            return;
        };
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.insights.clear_answer();
        let question = self.insights.question_generation;
        let scope = (revision, month.clone(), currency.clone());
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let result = owner.reader().question(
                revision,
                &month,
                &currency,
                topic,
                &Utc::now().date_naive().to_string(),
            );
            (owner, result)
        });
        cx.spawn(async move |this, cx| {
            let (owner, result) = task.await;
            let _ = this.update(cx, |this, cx| {
                let f = &mut this.finance;
                if f.generation != generation {
                    return;
                }
                f.busy = false;
                f.owner = Some(owner);
                if f.insights.question_generation != question || f.report_scope().as_ref() != Some(&scope) {
                    cx.notify();
                    return;
                }
                f.insights.answer = Some(match result {
                    Ok(Some(v)) if v["answer"].is_string() => {
                        f.insights.answer_topic = Some(topic);
                        let mut answer = v["answer"].as_str().unwrap_or_default().to_owned();
                        if let Some(count) = v["omitted"].as_u64().filter(|&n| n > 0) {
                            answer.push_str(&format!("\nOpen the complete report for {count} more results."));
                        }
                        if topic == "spending" && f.overview.as_ref().is_some_and(|r| r["transactionCount"] == 0) {
                            answer.push_str("\nNo posted records are available for this month and currency. Check the statement coverage before interpreting zero totals.");
                        }
                        answer
                    }
                    Err(FinancePublicationError::Stale) =>
                        "The saved records changed. Refresh Finance before asking again.".into(),
                    _ => "An answer is unavailable for this saved ledger or currency.".into(),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn budget_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        self.edit_budget(String::new(), None, window, cx);
    }
    pub(super) fn edit_budget(
        &mut self,
        name: String,
        target: Option<i64>,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.read_only() || self.example.is_some() {
            return;
        }
        let Some(currency) = self
            .currency
            .as_deref()
            .and_then(OrdinaryCurrency::for_code)
        else {
            return;
        };
        self.insights.review = None;
        self.insights.message.clear();
        let category = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Category")
                .validate(|v, _| v.encode_utf16().count() <= 80)
        });
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search existing categories")
                .validate(|v, _| v.encode_utf16().count() <= 80)
        });
        let amount = cx.new(|cx| InputState::new(window, cx).placeholder("Monthly amount"));
        category.update(cx, |field, cx| field.set_value(name, window, cx));
        if let Some(value) = target.filter(|n| *n >= 0) {
            // Inputs accept ungrouped decimals. Preserve minor units exactly
            // for zero-, two-, three- and four-decimal currencies.
            let unit = 10_i64.pow(currency.digits.into());
            let text = if unit == 1 {
                value.to_string()
            } else {
                format!(
                    "{}.{:0width$}",
                    value / unit,
                    value % unit,
                    width = currency.digits as usize
                )
            };
            amount.update(cx, |field, cx| field.set_value(text, window, cx));
        }
        let mut edits: Vec<_> = [&category, &amount]
            .into_iter()
            .map(|f| {
                cx.subscribe_in(f, window, move |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.finance.insights.review = None;
                        this.finance.insights.message.clear();
                        cx.notify();
                    }
                })
            })
            .collect();
        let search_id = search.entity_id();
        edits.push(cx.subscribe_in(&search, window, move |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(form) = &mut this.finance.insights.form {
                    if form.search.entity_id() == search_id {
                        form.choices = None;
                    }
                }
                cx.notify();
            }
        }));
        self.insights.form = Some(BudgetForm {
            search,
            category,
            amount,
            choices: None,
            _edits: edits,
        });
        cx.notify();
    }
    pub(super) fn review_budget_removal(&mut self, category: String, target: Option<i64>,
        w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.insights.form.is_some() {
            self.insights.message = "Finish the open budget edit before reviewing another target.".into();
            self.insights.message_dismissible = true;
            cx.notify();
            return;
        }
        self.edit_budget(category, target, w, cx);
        if self.insights.form.is_some() {
            self.budget_action(true, None, w, cx);
        }
    }

    fn budget_action(&mut self, remove: bool, expected: Option<&Arc<Value>>, w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>) {
        let save = expected.is_some();
        if self.busy || self.requires_reopen || self.read_only() || self.example.is_some() {
            return;
        }
        let Some((revision, month, currency)) = self.report_scope() else {
            return;
        };
        let Some(form) = &self.insights.form else {
            return;
        };
        if [&form.category, &form.amount]
            .into_iter()
            .any(|i| i.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()))
        {
            return;
        }
        let (category, amount) = (
            form.category.read(cx).value().to_string(),
            form.amount.read(cx).value().to_string(),
        );
        let form_id = (form.category.entity_id(), form.amount.entity_id());
        let scope = (revision, month.clone(), currency.clone());
        if save && !self.insights.review.as_ref().zip(expected)
            .is_some_and(|(live, expected)| Arc::ptr_eq(live, expected)) {
            return;
        }
        let review = self.insights.review.take();
        if save && !review.as_ref().is_some_and(|v|
            budget_review_matches(v, remove, &category, &amount, &scope))
        {
            self.insights.message = if remove {
                "Review the current saved target before removing it."
            } else {
                "Review the current category and amount before saving."
            }.into();
            self.insights.message_dismissible = true;
            cx.notify();
            return;
        }
        if save {
            self.discard_import_review();
            self.sources.reset_reviews();
        }
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.writing = save;
        self.insights.message.clear();
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let today = Utc::now().date_naive().to_string();
            let result = match (save, remove) {
                (true, false) => owner.budget_set(review.as_deref().expect("confirmed review"), &today),
                (true, true) => owner.budget_remove(review.as_deref().expect("confirmed review"), &today),
                (false, false) => owner.budget_review(revision, &month, &currency, &category, &amount, &today),
                (false, true) => owner.budget_remove_review(revision, &month, &currency, &category, &today),
            };
            (owner, result, category, amount)
        });
        cx.spawn(async move|this,cx|{
            let (owner,result,category,amount)=task.await;
            let _=this.update(cx,|this,cx|{
                let f=&mut this.finance;if f.generation!=generation{return;}
                f.busy=false;f.writing=false;f.owner=Some(owner);
                let same_form = f.insights.form.as_ref().is_some_and(|form|
                    (form.category.entity_id(), form.amount.entity_id()) == form_id
                    && form.category.read(cx).value().as_ref() == category.as_str()
                    && form.amount.read(cx).value().as_ref() == amount.as_str());
                match (save,result){
                    (false,Ok(Some(v))) if same_form && f.report_scope().as_ref() == Some(&scope)
                        && budget_review_matches(&v, remove, &category, &amount, &scope) => {
                        f.insights.review=Some(Arc::new(v));
                    }
                    (true,Ok(Some(receipt)))=>{
                        f.insights.form = None;
                        f.request(cx);
                        f.insights.message=if remove {
                            "Removed the reviewed recurring category target.".into()
                        } else {
                            format!("Saved recurring monthly budget {}.",receipt["formattedAmount"].as_str().unwrap_or(""))
                        };
                        f.insights.message_dismissible=true;
                    }
                    (_,Err(FinancePublicationError::Unknown))=>{
                        f.requires_reopen=true;f.state=None;f.overview=None;
                        f.insights.review=None;
                        f.insights.message="The budget outcome could not be confirmed. Reopen Finance to check the saved records.".into();
                        f.insights.message_dismissible=false;
                    }
                    _=>{
                        f.insights.message=if remove {
                            "A saved target for this category and currency could not be verified. Refresh Finance and review again."
                        } else {
                            "Check the category, currency and amount, then review the budget again."
                        }.into();
                        f.insights.message_dismissible=true;
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn insights_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        self.question_controls(false, cx).child(self.budget_controls(cx))
    }

    pub(super) fn quick_answers(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        self.question_controls(true, cx)
    }

    fn question_controls(&self, quick: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut questions = div().flex().flex_wrap().gap_2();
        for (topic, label) in [
            ("spending", "Spending summary"),
            ("recurring", "Recurring patterns"),
            ("duplicates", "Possible duplicate charges"),
            ("balances", "Account balances"),
        ] {
            questions = questions.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.question.{topic}"
                )))
                .label(label)
                .on_activate(
                    self.busy,
                    cx.listener(move |this, _, _, cx| this.finance.ask_finance(topic, cx)),
                ),
            );
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                finance_text(
                    "startup.finance.questions",
                    Role::Heading,
                    "Local Finance questions",
                )
                .text_lg(),
            )
            .child(finance_text("startup.finance.questions.privacy", Role::Group,
                "These calculations use the saved Finance records on this device. No question or financial data is sent to Muse."))
            .child(finance_text("startup.finance.questions.scope", Role::Group,
                format!("Dashboard totals for {} {} across all accounts. Transaction filters do not apply. Recurring patterns use all available history. Balances use the latest saved snapshots.",
                    self.month, self.currency.as_deref().unwrap_or_default())))
            .child(questions);
        if !quick {
            panel = panel.child(Button::new("startup.finance.questions.input.toggle")
                .label(if self.insights.local.is_some() { "Clear and close local question" } else { "Type a local question" })
                .on_activate(self.busy, cx.listener(|this, _, w, cx| this.finance.local_input(w, cx))));
        }
        if let Some((input, _)) = self.insights.local.as_ref().filter(|_| !quick) {
            let text = input.read(cx).value();
            let topic = route(&text);
            let prompt = if text.trim().is_empty() {
                "Calculate locally".to_owned()
            } else {
                format!("Show {} locally", destination(topic))
            };
            panel = panel
                .child(finance_text("startup.finance.questions.input.help", Role::Group,
                    "Use keywords such as bills, duplicates, net worth or upcoming charges. Other wording opens the spending summary. Change the month and currency above to adjust your view."))
                .child(Input::new(input).aria_label("Question for the local Finance calculator").disabled(self.busy))
                .child(Button::new("startup.finance.questions.input.answer")
                    .label(prompt)
                    .on_activate(self.busy || text.trim().is_empty(),
                        cx.listener(|this, _, w, cx| this.finance.submit_local(w, cx))));
        }
        if let Some(answer) = &self.insights.answer {
            let Some(topic) = self.insights.answer_topic else {
                return panel.child(finance_text("startup.finance.answer.unavailable", Role::Status, answer.clone()));
            };
            let currency = self.currency.as_deref().unwrap_or("");
            let scope = match topic {
                "recurring" => "Available history".to_owned(),
                "balances" => "Latest saved balances".to_owned(),
                _ => self.month.clone(),
            };
            panel = panel.child(finance_text("startup.finance.answer.scope", Role::Heading,
                format!("Calculated locally · {} · {scope} · {currency}", destination(topic))));
            panel = panel.child(finance_text(
                "startup.finance.answer",
                Role::Status,
                answer.clone(),
            ));
            if !self.activity.opened() {
                panel = panel.child(Button::new("startup.finance.answer.report")
                .label(match topic {
                    "spending" => "Review spending by category",
                    "balances" => "View account details",
                    _ => "Open complete report",
                })
                .on_activate(self.busy, cx.listener(move |this, _, _, cx| this.finance.open_question_results(topic, cx))));
            }
            if topic == "recurring" && !self.activity.opened() {
                panel = panel.child(Button::new("startup.finance.answer.forecast")
                    .label("See upcoming estimates")
                    .on_activate(self.busy, cx.listener(|this, _, _, cx| {
                        this.finance.open_forecast("forecast-30", 0, cx)
                    })));
            }
            panel = panel.child(Button::new("startup.finance.answer.dismiss")
                .label("Dismiss answer")
                .on_activate(self.busy, cx.listener(|this, _, _, cx| {
                    this.finance.insights.clear_answer();
                    cx.notify();
                })));
        }

        panel
    }
    pub(super) fn budget_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        if self.read_only() {
            return div();
        }
        let mut panel = div().flex().flex_col().gap_2();
        if !self.insights.message.is_empty() {
            panel = panel.child(self.finance_notice(
                "startup.finance.budget.status",
                &self.insights.message, self.insights.message_dismissible, |f| &mut f.insights.message, cx,
            ));
        }
        let Some(form) = &self.insights.form else {
            return panel.child(
                Button::new(if self.table.is_some() {
                    "startup.finance.budgets.edit"
                } else {
                    "startup.finance.budget.open"
                })
                .label("Set a category budget")
                .on_activate(
                    self.busy,
                    cx.listener(|this, _, w, cx| this.finance.budget_form(w, cx)),
                ),
            );
        };
        panel = panel
            .child(
                finance_text(
                    "startup.finance.budget.heading",
                    Role::Heading,
                    format!("Monthly category budget · {}", self.currency.as_deref().unwrap_or("")),
                )
                .text_lg(),
            )
            .child(
                finance_text(
                    "startup.finance.budget.help",
                    Role::Group,
                    "The target repeats each month in this currency. Only posted expenses and refunds count. Enter a nonnegative amount without thousands separators.",
                )
            )
            .child(
                Input::new(&form.category)
                    .aria_label("Budget category")
                    .disabled(self.busy),
            )
            .child(self.budget_choices(form, cx))
            .child(
                Input::new(&form.amount)
                    .aria_label("Monthly budget amount")
                    .disabled(self.busy),
            )
            .child(
                Button::new("startup.finance.budget.review")
                    .label("Review budget")
                    .on_activate(
                        self.busy,
                        cx.listener(|this, _, w, cx| this.finance.budget_action(false, None, w, cx)),
                    ),
            )
            .child(Button::new("startup.finance.budget.remove.review")
                .label("Review removing saved target")
                .on_activate(self.busy || form.category.read(cx).value().trim().is_empty(),
                    cx.listener(|this, _, w, cx| this.finance.budget_action(true, None, w, cx))))
            .child(
                Button::new("startup.finance.budget.cancel")
                    .label("Cancel budget edit")
                    .on_activate(
                        self.busy,
                        cx.listener(|this, _, _, cx| {
                            this.finance.insights.form = None;
                            this.finance.insights.review = None;
                            this.finance.insights.message.clear();
                            cx.notify();
                        }),
                    ),
            );
        if let Some(review) = &self.insights.review {
            let scope = &review["current"];
            let removing = review["action"] == "remove";
            let displayed_target = if removing && review["legacyNullTarget"] == true {
                "Legacy empty target (counted as zero)"
            } else { scope["formattedBudget"].as_str().unwrap_or("none") };
            let summary = format!("{} · {} spent in {} · Current recurring target {}",
                scope["category"].as_str().unwrap_or(""),
                scope["formattedSpent"].as_str().unwrap_or(""),
                scope["month"].as_str().unwrap_or(""),
                displayed_target);
            let summary = if removing { summary } else {
                format!("{summary} · New target {}", review["formattedAmount"].as_str().unwrap_or(""))
            };
            let expected = review.clone();
            panel = panel.child(finance_text("startup.finance.budget.selection", Role::Group, summary));
            if removing {
                panel = panel.child(finance_text("startup.finance.budget.remove.impact", Role::Group,
                    "Removing this target removes its recurring budget for every month in the selected currency. Recorded transactions and spending remain unchanged. A zero target is a saved budget and differs from removing the target."));
            }
            panel = panel.child(Button::new(if removing {
                    "startup.finance.budget.remove.confirm"
                } else { "startup.finance.budget.save" })
                .label(if removing { "Confirm remove recurring target" } else { "Save recurring budget" })
                .on_activate(self.busy, cx.listener(move |this, _, w, cx| {
                    this.finance.budget_action(removing, Some(&expected), w, cx);
                })));
        }
        panel
    }
}
