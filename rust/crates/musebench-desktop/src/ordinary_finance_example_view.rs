//! Independent fictional view. Saved fields, review bindings and rows remain owned by FinanceUi.
use super::*;
use crate::ordinary_code_actor::{FinanceExample, FinanceExampleTicket};
#[derive(Default)]
pub(super) struct ExampleUi {
    pub open: bool,
    pending: Option<FinanceExampleTicket>,
    result: Option<FinanceExample>,
    notice: String,
}
impl ExampleUi {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn show(&mut self, actor: &OrdinaryCodeActor) {
        if self.pending.is_some() {
            return;
        }
        self.open = true;
        self.result = None;
        match actor.finance_example() {
            Ok(ticket) => {
                self.pending = Some(ticket);
                self.notice = "Opening the fictional example…".into();
            }
            Err(_) => {
                self.notice =
                    "The example is unavailable. Your saved view and inputs are retained.".into()
            }
        }
    }
    pub fn poll(&mut self) -> bool {
        let Some(ticket) = self.pending.take() else {
            return false;
        };
        let Some(result) = ticket.poll() else {
            self.pending = Some(ticket);
            return false;
        };
        if !self.open {
            self.result = None;
            return true;
        }
        match result {
            Ok(Some(value)) => {
                self.result = Some(value);
                self.notice = String::new();
            }
            _ => {
                self.notice =
                    "The example is unavailable. Return to your Finance view to continue.".into()
            }
        }
        true
    }
    pub fn leave(&mut self) {
        self.open = false;
        self.result = None;
        self.notice.clear();
    }
}
impl OrdinaryCodeView {
    pub(super) fn finance_example_controls(
        &mut self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        panel=panel.child(div().id("ordinary.finance.example.heading").role(Role::Heading).aria_label("Fictional Finance example").child("Fictional Finance example"))
            .child(div().id("ordinary.finance.example.source").role(Role::Label)
                .aria_value("Fictional data from Example Bank").child("Fictional data from Example Bank"))
            .child(Button::new("ordinary.finance.example.leave").label("Return to my Finance view").on_click(cx.listener(|this,_,_,cx|{this.finance.example.leave();cx.notify();})));
        if !self.finance.example.notice.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.finance.example.status")
                    .role(Role::Status)
                    .aria_label(self.finance.example.notice.clone())
                    .child(self.finance.example.notice.clone()),
            );
        }
        let Some(value) = &self.finance.example.result else {
            return panel;
        };
        let totals = &value.formatted;
        for (id, label) in [
            ("ordinary.finance.example.period", format!("{} · {} · {} example transactions this month", value.month, value.currency, value.transaction_count)),
            ("ordinary.finance.example.flow", format!("Income {} · spending {} · net cash flow {}", totals.income, totals.spending, totals.cash_flow)),
            ("ordinary.finance.example.balances", format!("Assets {} · debt {} · net worth {}", totals.assets, totals.debt, totals.net_worth)),
        ] {
            panel = panel.child(div().id(id).role(Role::Label).aria_value(label.clone()).child(label));
        }
        panel = panel.child(
                div()
                    .id("ordinary.finance.example.accounts.heading")
                    .role(Role::Heading)
                    .aria_label("Example accounts")
                    .child("Example accounts"),
            );
        for (i, account) in value.accounts.iter().enumerate() {
            let label = format!(
                "{} · {} · {} · balance {}",
                account.name,
                if account.r#type == "credit" {
                    "Credit"
                } else {
                    "Deposit"
                },
                account.currency,
                account.balance
            );
            panel = panel.child(
                div()
                    .id(SharedString::from(format!(
                        "ordinary.finance.example.account.{i}"
                    )))
                    .role(Role::Group)
                    .aria_label(label.clone())
                    .child(label),
            );
        }
        panel = panel.child(
            div()
                .id("ordinary.finance.example.history.heading")
                .role(Role::Heading)
                .aria_label("Six months of example income and spending")
                .child("Six months of example income and spending"),
        );
        for (i, row) in value.months.iter().enumerate() {
            let label = format!(
                "{} · income {} · spending {}",
                row.month, row.income, row.spending
            );
            panel = panel.child(
                div()
                    .id(SharedString::from(format!(
                        "ordinary.finance.example.month.{i}"
                    )))
                    .role(Role::Group)
                    .aria_label(label.clone())
                    .child(label),
            );
        }
        panel = panel.child(
            div()
                .id("ordinary.finance.example.categories.heading")
                .role(Role::Heading)
                .aria_label("Example spending by category")
                .child("Example spending by category"),
        );
        for (i, row) in value.categories.iter().enumerate() {
            let label = format!("{}: {}", row.category, row.amount);
            panel = panel.child(
                div()
                    .id(SharedString::from(format!(
                        "ordinary.finance.example.category.{i}"
                    )))
                    .role(Role::Group)
                    .aria_label(label.clone())
                    .child(label),
            );
        }
        panel
    }
}
