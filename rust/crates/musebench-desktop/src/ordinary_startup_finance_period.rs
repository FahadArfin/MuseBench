use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::accessibility::DirectButtonActivation;
use chrono::NaiveDate;
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputState},
    },
    *,
};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Destination {
    Personal,
    Example,
}
#[derive(Default)]
pub(super) struct MonthEntry {
    field: Option<Entity<InputState>>,
    destination: Option<Destination>,
    error: bool,
}
fn valid_month(value: &str) -> bool {
    let value = value.as_bytes();
    value.len() == 7
        && value[..4].iter().all(u8::is_ascii_digit)
        && value[4] == b'-'
        && matches!(
            &value[5..],
            b"01"
                | b"02"
                | b"03"
                | b"04"
                | b"05"
                | b"06"
                | b"07"
                | b"08"
                | b"09"
                | b"10"
                | b"11"
                | b"12"
        )
}
impl MonthEntry {
    pub(super) fn editing(&self) -> bool {
        self.field.is_some()
    }

    pub(super) fn render(
        &self,
        month: &str,
        destination: Destination,
        busy: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut out = div().flex().flex_wrap().items_center().gap_2();
        if let Some(field) = self
            .field
            .as_ref()
            .filter(|_| self.destination == Some(destination))
        {
            out = out
                .child(Input::new(field).aria_label("Finance month (YYYY-MM)"))
                .child(
                    Button::new("startup.finance.period.apply")
                        .label("Show month")
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, w, cx| {
                                this.finance.apply_period(destination, w, cx)
                            }),
                        ),
                )
                .child(
                    Button::new("startup.finance.period.cancel")
                        .label("Cancel month change")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.finance.period = MonthEntry::default();
                                cx.notify();
                            }),
                        ),
                );
            if self.error {
                out = out.child(finance_text(
                    "startup.finance.period.invalid",
                    Role::Status,
                    "Enter a month as YYYY-MM.",
                ));
            }
        } else {
            let initial = month.to_owned();
            out = out.child(
                Button::new("startup.finance.period.open")
                    .label("Choose month")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, w, cx| {
                            let field = cx.new(|cx| {
                                InputState::new(w, cx)
                                    .placeholder("YYYY-MM")
                                    .validate(|v, _| v.encode_utf16().count() <= 7)
                            });
                            field.update(cx, |f, cx| f.set_value(initial.clone(), w, cx));
                            this.finance.period = MonthEntry {
                                field: Some(field),
                                destination: Some(destination),
                                error: false,
                            };
                            cx.notify();
                        }),
                    ),
            );
        }
        out
    }
}
impl FinanceBrowse {
    fn apply_period(
        &mut self,
        destination: Destination,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy
            || self.period.destination != Some(destination)
            || self.example.is_some() != (destination == Destination::Example)
        {
            return;
        }
        let Some(field) = self.period.field.as_ref() else {
            return;
        };
        if field.update(cx, |f, cx| f.marked_text_range(window, cx).is_some()) {
            return;
        }
        let value = field.read(cx).value().to_string();
        if !valid_month(&value)
            || NaiveDate::parse_from_str(&format!("{value}-01"), "%Y-%m-%d").is_err()
        {
            self.period.error = true;
            cx.notify();
            return;
        }
        if let Some(example) = self.example.as_mut() {
            if !example.show_month(&value) {
                self.period.error = true;
                cx.notify();
                return;
            }
        } else if self.month != value {
            self.change_period(Some(value), None, window, cx);
            return;
        }
        self.period = Default::default();
        cx.notify();
    }
}

pub(super) fn category_row(
    prefix: &str,
    index: usize,
    category: &Value,
    report: &Value,
) -> Stateful<Div> {
    let amount = category["formattedAmount"].as_str().unwrap_or("");
    let label = category["category"].as_str().unwrap_or("");
    let mut row = finance_text(
        format!("{prefix}.{index}"),
        Role::Group,
        format!("{label}  {amount}"),
    )
    .flex()
    .flex_col()
    .gap_1();
    if let (Some(value), Some(spending)) = (
        category["amountMinor"].as_i64(),
        report["spending"].as_i64(),
    ) {
        let share = (value.max(0) as f64 / spending.max(1) as f64).min(1.0);
        row = row.child(
            div()
                .max_w(px(200.))
                .w_full()
                .h(px(4.))
                .bg(rgb(0xc7cbd1))
                .child(div().w(relative(share as f32)).h_full().bg(rgb(0x5576d8))),
        );
    }
    row
}
