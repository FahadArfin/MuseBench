//! Recurring per-currency category targets, reviewed against the saved revision.
use super::*;

#[derive(Clone)]
pub(super) struct Binding {
    revision: u64,
    month: String,
    currency: String,
    category: String,
    amount: String,
}
#[derive(Clone)]
pub(super) struct Reviewed {
    binding: Binding,
    expected: Option<i64>,
    amount_minor: i64,
}
pub(super) struct BudgetUi {
    category: Entity<InputState>,
    amount: Entity<InputState>,
    review: Option<Reviewed>,
    saved: Option<(String, String)>,
    notice: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Review {
    revision: u64,
    month: String,
    currency: String,
    category: String,
    digits: u8,
    budget_minor: Option<i64>,
    spent_minor: i64,
    formatted_budget: Option<String>,
    formatted_spent: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Receipt {
    revision: u64,
    month: String,
    currency: String,
    category: String,
    amount_minor: i64,
    formatted_amount: String,
}
struct Currency {
    code: String,
    digits: u8,
}
impl musebench_core::finance::CurrencyRuntime for Currency {
    fn digits(&self, code: &str) -> Result<u8, musebench_core::finance::FinanceError> {
        if code == self.code {
            Ok(self.digits)
        } else {
            Err(musebench_core::finance::FinanceError::new(
                "Currency changed.",
            ))
        }
    }
    fn format_minor(
        &self,
        _: f64,
        _: &str,
    ) -> Result<String, musebench_core::finance::FinanceError> {
        Err(musebench_core::finance::FinanceError::new(
            "Formatting unavailable.",
        ))
    }
}
impl BudgetUi {
    pub(super) fn invalidate_review(&mut self) { self.review=None;self.saved=None;self.notice.clear(); }
    pub fn new(window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> Self {
        Self {
            category: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Category")
                    .validate(|s, _| s.encode_utf16().count() <= 80 && !s.contains('\0'))
            }),
            amount: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Monthly amount")
                    .validate(|s, _| s.len() <= 80 && !s.contains('\0'))
            }),
            review: None,
            saved: None,
            notice: String::new(),
        }
    }
    pub fn has_unsaved(&self, cx: &Context<OrdinaryCodeView>) -> bool {
        let category = self.category.read(cx).value().to_string();
        let amount = self.amount.read(cx).value().to_string();
        (!category.is_empty() || !amount.is_empty())
            && self.saved.as_ref() != Some(&(category, amount))
    }
    pub(super) fn composing(
        &self,
        window: &mut Window,
        cx: &mut Context<OrdinaryCodeView>,
    ) -> bool {
        self.category
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self
                .amount
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
    }
    fn binding(
        &self,
        state: &Option<State>,
        currency: &Entity<InputState>,
        month: &Entity<InputState>,
        cx: &Context<OrdinaryCodeView>,
    ) -> Option<Binding> {
        Some(Binding {
            revision: state.as_ref()?.revision,
            month: month.read(cx).value().to_string(),
            currency: currency.read(cx).value().to_string(),
            category: self.category.read(cx).value().to_string(),
            amount: self.amount.read(cx).value().to_string(),
        })
    }
    fn matches(
        &self,
        b: &Binding,
        state: &Option<State>,
        currency: &Entity<InputState>,
        month: &Entity<InputState>,
        cx: &Context<OrdinaryCodeView>,
    ) -> bool {
        self.binding(state, currency, month, cx).is_some_and(|v| {
            v.revision == b.revision
                && v.month == b.month
                && v.currency == b.currency
                && v.category == b.category
                && v.amount == b.amount
        })
    }
    pub fn review_result(
        &mut self,
        b: Binding,
        result: Result<Value, HostError>,
        state: &Option<State>,
        currency: &Entity<InputState>,
        month: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<OrdinaryCodeView>,
    ) {
        self.review = None;
        if self.composing(window, cx) || !self.matches(&b, state, currency, month, cx) {
            self.notice = "Budget inputs changed; review again.".into();
            return;
        }
        let Ok(value) = result else {
            self.notice = "Budget review unavailable; reload Finance.".into();
            return;
        };
        let Ok(v) = serde_json::from_value::<Review>(value) else {
            self.notice = "Budget review unavailable.".into();
            return;
        };
        if v.revision != b.revision
            || v.month != b.month
            || v.currency != b.currency
            || v.category != b.category
            || v.digits > 6
            || v.budget_minor.is_some_and(|n| n < 0)
            || v.formatted_spent.len() > 128
            || v.formatted_budget.as_ref().is_some_and(|s| s.len() > 128)
        {
            self.notice = "Budget review unavailable.".into();
            return;
        }
        let runtime = Currency {
            code: b.currency.clone(),
            digits: v.digits,
        };
        let amount_minor = match musebench_core::finance_protocol::parse_budget(
            &b.amount, &b.currency, &runtime,
        ) {
            Ok(amount) => amount,
            Err(error) => {
                // The parser distinguishes decimal syntax, precision and range,
                // so the person can correct the retained draft directly.
                self.notice = error.message;
                return;
            }
        };
        if amount_minor < 0 {
            self.notice = "Budget must be non-negative.".into();
            return;
        }
        self.notice = format!(
            "{} · {} spent in {} · current recurring target {} · new target {}",
            b.category,
            v.formatted_spent,
            b.month,
            v.formatted_budget.unwrap_or_else(|| "none".into()),
            b.amount
        );
        let _ = v.spent_minor;
        self.review = Some(Reviewed {
            binding: b,
            expected: v.budget_minor,
            amount_minor,
        });
    }
    pub fn set_result(
        &mut self,
        r: Reviewed,
        result: Result<Value, HostError>,
        state: &mut Option<State>,
        unknown: &mut bool,
        message: &mut String,
    ) {
        self.review = None;
        match result {
            Ok(v) => {
                match serde_json::from_value::<Receipt>(v) {
                    Ok(v)
                        if v.revision == r.binding.revision + 1
                            && v.month == r.binding.month
                            && v.currency == r.binding.currency
                            && v.category == r.binding.category
                            && v.amount_minor == r.amount_minor
                            && v.formatted_amount.len() <= 128 =>
                    {
                        self.saved = Some((r.binding.category, r.binding.amount));
                        *state = None;
                        *message = format!(
                            "Saved recurring monthly budget {}. Reload Finance to review.",
                            v.formatted_amount
                        );
                    }
                    _ => {
                        *unknown = true;
                        *message="Budget save could not be confirmed. Review saved Finance in a new window.".into();
                    }
                }
            }
            Err(HostError::UnknownOutcome | HostError::Disconnected) => {
                *unknown = true;
                *message =
                    "Budget save could not be confirmed. Review saved Finance in a new window."
                        .into();
            }
            Err(_) => {
                *message =
                    "Budget changed or was rejected. Reload Finance and review again.".into();
            }
        }
    }
}
impl OrdinaryCodeView {
    pub(super) fn finance_budget_controls(
        &mut self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let busy =
            self.closing || self.actor_stopped || self.finance.busy() || self.finance.unknown;
        panel=panel.child(div().id("ordinary.finance.budget.heading").role(Role::Heading).aria_label("Monthly category budgets").child("Monthly category budgets"))
   .child("Targets repeat each month for this currency. Review spending for the selected month before saving.")
   .child(Input::new(&self.finance.budget.category).aria_label("Budget category").disabled(busy))
   .child(Input::new(&self.finance.budget.amount).aria_label("Monthly budget amount").disabled(busy))
   .child(Button::new("ordinary.finance.budget.clear").label("Clear budget fields").disabled(busy).on_click(cx.listener(|this,_,window,cx|{if this.finance.budget.composing(window,cx){this.finance.budget.notice="Finish composing before clearing.".into();return;}this.finance.budget.category.update(cx,|v,cx|v.set_value(String::new(),window,cx));this.finance.budget.amount.update(cx,|v,cx|v.set_value(String::new(),window,cx));this.finance.budget.review=None;this.finance.budget.saved=None;this.finance.budget.notice.clear();cx.notify();})))
   .child(Button::new("ordinary.finance.budget.review").label("Review budget").disabled(busy||self.finance.state.is_none()).on_click(cx.listener(|this,_,window,cx|{if this.finance.composing(window,cx)||this.finance.overview.composing(window,cx){this.finance.budget.notice="Finish composing before review.".into();return;}if let Some(b)=this.finance.budget.binding(&this.finance.state,&this.finance.currency,&this.finance.overview.month,cx){this.finance.budget.review=None;let params=json!({"operation":"budgetReview","revision":b.revision,"month":b.month,"currency":b.currency,"category":b.category});this.finance.start(&this.actor,params,Purpose::BudgetReview(b));}cx.notify();})))
   .child(div().id("ordinary.finance.budget.notice").role(Role::Status).aria_label(self.finance.budget.notice.clone()).child(self.finance.budget.notice.clone()));
        if let Some(review) = self.finance.budget.review.clone() {
            let valid = self.finance.budget.matches(
                &review.binding,
                &self.finance.state,
                &self.finance.currency,
                &self.finance.overview.month,
                cx,
            );
            panel=panel.child(Button::new("ordinary.finance.budget.save").label("Save recurring budget").disabled(busy||!valid).on_click(cx.listener(move|this,_,window,cx|{if this.finance.composing(window,cx)||this.finance.overview.composing(window,cx)||!this.finance.budget.matches(&review.binding,&this.finance.state,&this.finance.currency,&this.finance.overview.month,cx){this.finance.budget.review=None;this.finance.budget.notice="Inputs changed; review again.".into();}else{let b=&review.binding;let params=json!({"operation":"budgetSet","revision":b.revision,"month":b.month,"currency":b.currency,"category":b.category,"amount":b.amount,"expectedMinor":review.expected});this.finance.start(&this.actor,params,Purpose::BudgetSet(review.clone()));}cx.notify();})));
        }
        panel
    }
}
