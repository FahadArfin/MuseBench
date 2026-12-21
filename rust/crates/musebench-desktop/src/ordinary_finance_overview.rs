//! Read-only local Finance overview, bound to a ledger revision and view scope.
use super::*;
#[derive(Clone)]
struct Scope {
    revision: u64,
    month: String,
    currency: String,
}

include!("ordinary_finance_report.rs");
enum Purpose {
    Overview(Scope),
    Question(Scope, &'static str),
}
struct Pending {
    purpose: Purpose,
    ticket: FinanceTicket,
}
pub(in crate::ordinary_code_view) struct OverviewUi {
    pub month: Entity<InputState>,
    pending: Option<Pending>,
    overview: Option<Value>,
    history: Option<Vec<CashFlowMonth>>,
    recurring: Option<RecurringPatterns>,
    answer: Option<Value>,
    pub notice: String,
}
fn text(v: &Value, max: usize) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty() && s.len() <= max)
}
impl OverviewUi {
    pub fn new(window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> Self {
        Self {
            month: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("YYYY-MM")
                    .validate(|s, _| s.len() <= 7 && s.is_ascii())
            }),
            pending: None,
            overview: None,
            history: None,
            recurring: None,
            answer: None,
            notice: String::new(),
        }
    }
    pub fn changed(&mut self) {
        self.overview = None;
        self.history = None;
        self.recurring = None;
        self.answer = None;
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn composing(&self, window: &mut Window, cx: &mut Context<OrdinaryCodeView>) -> bool {
        self.month
            .update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
    }
    fn matches(
        &self,
        scope: &Scope,
        state: &Option<State>,
        currency: &Entity<InputState>,
        cx: &Context<OrdinaryCodeView>,
    ) -> bool {
        state.as_ref().is_some_and(|v| v.revision == scope.revision)
            && self.month.read(cx).value().as_ref() == scope.month
            && currency.read(cx).value().as_ref() == scope.currency
    }
    pub fn poll(
        &mut self,
        state: &Option<State>,
        currency: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<OrdinaryCodeView>,
    ) -> bool {
        let Some(pending) = self.pending.take() else {
            return false;
        };
        let Some(result) = pending.ticket.poll() else {
            self.pending = Some(pending);
            return false;
        };
        let scope = match &pending.purpose {
            Purpose::Overview(s) | Purpose::Question(s, _) => s,
        };
        if self.composing(window, cx) || !self.matches(scope, state, currency, cx) {
            self.changed();
            self.notice = "Selection changed; request the local result again.".into();
            return true;
        }
        match (pending.purpose, result) {
            (Purpose::Overview(scope), Ok(value)) => {
                let f = &value["formatted"];
                let valid = value["revision"] == scope.revision
                    && value["month"] == scope.month
                    && value["currency"] == scope.currency
                    && [
                        "income",
                        "spending",
                        "cashFlow",
                        "previousSpending",
                        "pending",
                    ]
                    .iter()
                    .all(|k| text(&f[*k], 128).is_some())
                    && (f["netWorth"].is_null() || text(&f["netWorth"], 128).is_some())
                    && value["accountCount"].as_u64().is_some_and(|v| v <= 100)
                    && value["unknownBalances"].as_u64().is_some_and(|v| v <= 100)
                    && value["transactionCount"]
                        .as_u64()
                        .is_some_and(|v| v <= 25000)
                    && value["omittedCategories"]
                        .as_u64()
                        .is_some_and(|v| v <= 25000)
                    && value["categories"].as_array().is_some_and(|items| {
                        items.len() <= 10
                            && items.iter().all(|r| {
                                text(&r["category"], 400).is_some()
                                    && text(&r["formattedAmount"], 128).is_some()
                            })
                    });
                self.history = if valid { cash_flow_history(&value, &scope.month) } else { None };
                self.recurring = if valid { recurring_patterns(&value, &scope.currency) } else { None };
                self.overview = if valid { Some(value) } else { None };
                self.notice = if valid {
                    "Overview calculated locally."
                } else {
                    "Overview unavailable; reload saved Finance."
                }
                .into();
            }
            (Purpose::Question(scope, topic), Ok(value)) => {
                let valid = value["revision"] == scope.revision
                    && value["month"] == scope.month
                    && value["currency"] == scope.currency
                    && value["topic"] == topic
                    && text(&value["answer"], 8192).is_some()
                    && value["omitted"].as_u64().is_some_and(|v| v <= 25000);
                self.answer = if valid { Some(value) } else { None };
                self.notice = if valid {
                    "Local answer ready."
                } else {
                    "Local answer unavailable; reload saved Finance."
                }
                .into();
            }
            _ => {
                self.changed();
                self.notice =
                    "Local Finance changed or is unavailable; reload saved Finance.".into();
            }
        }
        true
    }
}
impl OrdinaryCodeView {
    pub(super) fn finance_overview_controls(
        &mut self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let busy = self.closing
            || self.actor_stopped
            || self.finance.busy()
            || self.finance.unknown;
        panel=panel.child(div().id("ordinary.finance.overview.heading").role(Role::Heading).aria_label("Local Finance overview").child("Local Finance overview"))
            .child("Choose a month and the currency above. Values are calculated locally from saved transactions; currencies are not combined.")
            .child(Input::new(&self.finance.overview.month).aria_label("Overview month, YYYY-MM").disabled(busy));
        if let Some(state) = &self.finance.state {
            let revision = state.revision;
            for (id, label, topic) in [
                ("overview", "Show overview", None),
                ("spending", "Ask about spending", Some("spending")),
                (
                    "recurring",
                    "Ask about recurring charges",
                    Some("recurring"),
                ),
                (
                    "duplicates",
                    "Ask about duplicate charges",
                    Some("duplicates"),
                ),
                ("balances", "Ask about balances", Some("balances")),
            ] {
                panel=panel.child(Button::new(SharedString::from(format!("ordinary.finance.local.{id}"))).label(label).disabled(busy).on_click(cx.listener(move|this,_,window,cx|{
                    if this.finance.overview.composing(window,cx)||this.finance.currency.update(cx,|i,cx|i.marked_text_range(window,cx).is_some()){this.finance.message="Finish composing before viewing Finance.".into();cx.notify();return;}
                    let month=this.finance.overview.month.read(cx).value().to_string();let currency=this.finance.currency.read(cx).value().to_string();
                    if !scope_valid(&month,&currency)||this.finance.state.as_ref().is_none_or(|s|s.revision!=revision){this.finance.message="Enter a valid month (YYYY-MM) and three-letter currency, then load Finance.".into();cx.notify();return;}
                    let scope=Scope{revision,month:month.clone(),currency:currency.clone()};
                    let (params,purpose)=if let Some(topic)=topic{(json!({"operation":"question","revision":revision,"month":month,"currency":currency,"topic":topic}),Purpose::Question(scope,topic))}else{(json!({"operation":"overview","revision":revision,"month":month,"currency":currency}),Purpose::Overview(scope))};
                    match this.actor.finance_request(params){Ok(ticket)=>{this.finance.overview.pending=Some(Pending{purpose,ticket});this.finance.message="Calculating locally...".into();},Err(_)=>this.finance.message="Local Finance is unavailable.".into()}cx.notify();
                })));
            }
        } else {
            panel = panel.child("Load saved Finance to view the overview and local answers.");
        }
        if let Some(v) = &self.finance.overview.overview {
            let f = &v["formatted"];
            let money = |key: &str| f[key].as_str().map(cash_flow_display_money).unwrap_or("");
            let label=format!("{} {}: income {}, spending {}, cash flow {}. Previous spending {}. Pending {}. {} posted transactions. {} of {} account balances unavailable.",v["month"].as_str().unwrap_or(""),v["currency"].as_str().unwrap_or(""),money("income"),money("spending"),money("cashFlow"),money("previousSpending"),money("pending"),v["transactionCount"],v["unknownBalances"],v["accountCount"]);
            panel = panel.child(
                div()
                    .id("ordinary.finance.overview.summary")
                    .role(Role::Group)
                    .aria_label(label.clone())
                    .child(label),
            );
            let balance = f["netWorth"]
                .as_str()
                .map(cash_flow_display_money)
                .map(str::to_owned)
                .unwrap_or_else(|| "Unavailable; CSV imports do not establish balances.".into());
            panel = panel.child(format!("Net worth: {balance}"));
            panel=panel.child(report_details(v,self.finance.overview.history.as_deref(),self.finance.overview.recurring.as_ref()));
            if let Some(items) = v["categories"].as_array() {
                panel = panel.child(div().id("ordinary.finance.overview.categories").role(Role::Heading).aria_label("Spending by category").child("Spending by category"));
                if items.is_empty() {
                    panel = panel.child("No posted category spending for this month and currency.");
                }
                for (i, item) in items.iter().enumerate() {
                    let label = format!(
                        "{}: {}",
                        item["category"].as_str().unwrap_or(""),
                        item["formattedAmount"].as_str().unwrap_or("")
                    );
                    let mut row = div()
                            .id(SharedString::from(format!(
                                "ordinary.finance.overview.category.{i}"
                            )))
                            .role(Role::Group)
                            .aria_label(label.clone())
                            .child(label);
                    if let (Some(amount),Some(total))=(item["amountMinor"].as_i64(),v["spending"].as_i64()) {
                        if amount.unsigned_abs() <= 9_007_199_254_740_991 && total.unsigned_abs() <= 9_007_199_254_740_991 {
                            let share=(amount.max(0) as f64 / total.max(1) as f64).min(1.);
                            row=row.child(div().w(px(160.)).h(px(4.)).bg(rgb(0xc7cbd1))
                                .child(div().w(px((160.*share) as f32)).h_full().bg(rgb(0x5576d8))));
                        }
                    }
                    panel=panel.child(row);
                }
            }
            if v["omittedCategories"].as_u64().unwrap_or(0) > 0 {
                panel = panel.child(format!(
                    "{} more categories not shown.",
                    v["omittedCategories"]
                ));
            }
        }
        if let Some(v) = &self.finance.overview.answer {
            let answer = format!(
                "{} for {} {}: {}",
                v["topic"].as_str().unwrap_or(""),
                v["month"].as_str().unwrap_or(""),
                v["currency"].as_str().unwrap_or(""),
                v["answer"].as_str().unwrap_or("")
            );
            panel = panel.child(
                div()
                    .id("ordinary.finance.local.answer")
                    .role(Role::Status)
                    .aria_label(answer.clone())
                    .child(answer),
            );
            if v["omitted"].as_u64().unwrap_or(0) > 0 {
                panel = panel.child(format!("{} additional results not shown.", v["omitted"]));
            }
        }
        panel
    }
}

#[cfg(test)]
mod history_tests {
    use super::{cash_flow_history,recurring_patterns,recurring_date_valid};
    use ::core::prelude::v1::test;
    use serde_json::{json, Value};

    fn history() -> Value {
        let months: Vec<_> = ["2025-08", "2025-09", "2025-10", "2025-11", "2025-12", "2026-01"]
            .into_iter()
            .map(|month| json!({"month":month,"income":10000,"spending":-123,"formattedIncome":"$100.00","formattedSpending":"-$1.23"}))
            .collect();
        json!({"income":10000,"spending":-123,"months":months})
    }
    #[test]
    fn original_six_month_span_preserves_signed_refunds_and_rejects_unreported_or_foreign_history() {
        let value=history();
        let rows=cash_flow_history(&value,"2026-01").unwrap();
        assert_eq!(rows.len(),6);assert_eq!(rows[0].month,"2025-08");assert_eq!(rows[5].month,"2026-01");assert_eq!(rows[5].spending,-123);
        for missing in [json!({}),json!({"months":null}),json!({"months":[]})] { assert!(cash_flow_history(&missing,"2026-01").is_none()); }
        let mut wrong=value.clone();wrong["months"][0]["month"]=json!("2025-09");assert!(cash_flow_history(&wrong,"2026-01").is_none());
        let mut missing=value.clone();missing["months"][1]["formattedIncome"]=Value::Null;assert!(cash_flow_history(&missing,"2026-01").is_none());
        let mut unsafe_amount=value.clone();unsafe_amount["months"][2]["income"]=json!(9_007_199_254_740_992_i64);assert!(cash_flow_history(&unsafe_amount,"2026-01").is_none());
        let mut foreign=value.clone();foreign["spending"]=json!(0);assert!(cash_flow_history(&foreign,"2026-01").is_none());
        assert!(cash_flow_history(&value,"2026-02").is_none());
    }
    #[test]
    fn recurring_rows_keep_estimate_scope_and_distinguish_empty_from_unavailable() {
        let value=json!({"recurring":[{"merchant":"Stream Club","accountId":"one","amountMinor":1100,"currency":"USD","cadence":"Monthly","nextDate":"2028-02-29","estimated":true,"occurrences":3,"change":100,"formattedAmount":"$11.00","formattedChange":"$1.00"}],"omittedRecurring":0});
        let rows=recurring_patterns(&value,"USD").unwrap();assert_eq!(rows.rows.len(),1);assert_eq!(rows.rows[0].change,100);
        assert!(recurring_patterns(&value,"JPY").is_none());
        assert!(recurring_patterns(&json!({"recurring":[],"omittedRecurring":0}),"USD").unwrap().rows.is_empty());
        for missing in [json!({}),json!({"recurring":null,"omittedRecurring":null}),json!({"recurring":[],"omittedRecurring":1})] { assert!(recurring_patterns(&missing,"USD").is_none()); }
        for (field,invalid) in [("estimated",json!(false)),("cadence",json!("Daily")),("occurrences",json!(2)),("amountMinor",json!(9_007_199_254_740_992_i64)),("nextDate",json!("2027-02-29")),("formattedAmount",Value::Null)] {
            let mut changed=value.clone();changed["recurring"][0][field]=invalid;assert!(recurring_patterns(&changed,"USD").is_none());
        }
        assert!(recurring_date_valid("2028-02-29"));assert!(!recurring_date_valid("2100-02-29"));assert!(!recurring_date_valid("2026-11-31"));
        let mut too_many=value.clone();too_many["recurring"]=json!(vec![value["recurring"][0].clone();31]);assert!(recurring_patterns(&too_many,"USD").is_none());
    }
}
