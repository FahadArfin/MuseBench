use super::*;
use gpui_kit::prelude::FluentBuilder;
use std::{
    cell::Cell,
    f32::consts::{FRAC_PI_2, TAU},
    rc::Rc,
};

pub(super) struct Selection {
    period: usize,
    selected: Option<usize>,
}
impl Default for Selection {
    fn default() -> Self {
        Self {
            period: 2,
            selected: None,
        }
    }
}
fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(17.))
        .child(text.into())
}
fn line() -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .min_w_0()
}
fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("—")
}
fn day(value: &str) -> String {
    value
        .parse::<NaiveDate>()
        .map(|d| d.format("%b %-d").to_string())
        .unwrap_or_default()
}
fn color(i: usize, cx: &App) -> Rgba {
    [
        design::blue(cx),
        design::green(cx),
        rgb(0xe9af55),
        rgb(0xb893ed),
        design::red(cx),
        rgb(0x50bfcf),
    ][i % 6]
}
fn select(v: &mut OrdinaryStartupView, index: usize, cx: &mut Context<OrdinaryStartupView>) {
    let s = &mut v.finance.spending.selected;
    *s = (*s != Some(index)).then_some(index);
    cx.notify();
}

impl Selection {
    fn donut(
        &self,
        period: &Value,
        slices: &[Value],
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Stateful<Div> {
        let mut angle = 0.;
        let mut arcs = Vec::new();
        for (i, s) in slices.iter().enumerate() {
            let start = angle;
            angle += TAU * s["share"].as_f64().unwrap_or_default() as f32;
            arcs.push((start, angle, color(i, cx), self.selected == Some(i)));
        }
        let hits = arcs.clone();
        let center = Rc::new(Cell::new(None));
        let paint = center.clone();
        let ring = canvas(
            move |b, _, _| paint.set(Some(b.center())),
            move |b, _, win, _| {
                let c = b.center();
                for &(a, z, tint, active) in &arcs {
                    let gap = ((z - a) * 0.08).min(0.014);
                    let steps = ((z - a) * 34.).ceil().max(2.) as usize;
                    let mut path = PathBuilder::stroke(px(if active { 23. } else { 17. }));
                    for j in 0..=steps {
                        let t = a + gap + (z - a - gap * 2.) * j as f32 / steps as f32;
                        let pt = point(c.x + px(t.sin() * 78.), c.y - px(t.cos() * 78.));
                        if j == 0 {
                            path.move_to(pt);
                        } else {
                            path.line_to(pt);
                        }
                    }
                    if let Ok(p) = path.build() {
                        win.paint_path(p, tint);
                    }
                }
            },
        )
        .absolute()
        .size_full();
        div()
            .id("finance.spending.chart")
            .relative()
            .size(px(184.))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(ring)
            .child(caption("Purchases", cx))
            .child(
                div()
                    .max_w(px(128.))
                    .truncate()
                    .child(heading(field(period, "total").to_owned())),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &MouseDownEvent, _, cx| {
                    let Some(c) = center.get() else {
                        return;
                    };
                    let x = f32::from(e.position.x - c.x);
                    let y = f32::from(e.position.y - c.y);
                    if !(61. ..=92.).contains(&x.hypot(y)) {
                        return;
                    }
                    let angle = (y.atan2(x) + FRAC_PI_2).rem_euclid(TAU);
                    if let Some(i) = hits.iter().position(|&(_, end, _, _)| angle < end) {
                        select(v, i, cx);
                    }
                }),
            )
    }

    pub(super) fn render(
        &self,
        data: &Value,
        sample: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut root = div().w_full().min_w_0().flex().flex_col().gap_3();
        if data.is_null() {
            return root;
        }
        let period = &data["periods"][self.period];
        let mut panel = design::card(cx);
        let mut tabs = line().rounded(px(10.)).p_1().bg(cx.theme().background);
        for (i, label) in ["Day", "Week", "Month"].into_iter().enumerate() {
            tabs = tabs.child(
                finance_tab_button(
                    Button::new(("finance.spending.period", i)).label(label),
                    self.period == i,
                    cx,
                )
                .on_activate(
                    false,
                    cx.listener(move |v, _, _, cx| {
                        v.finance.spending = Selection {
                            period: i,
                            selected: None,
                        };
                        cx.notify();
                    }),
                ),
            );
        }
        panel = panel.child(
            line()
                .flex_wrap()
                .child(heading(if sample {
                    "Sample spending"
                } else {
                    "Where your money goes"
                }))
                .child(tabs),
        );
        if let Some(slices) = period["slices"].as_array() {
            let end = day(field(period, "end"));
            let start = day(field(period, "start"));
            let dates = if start == end {
                end
            } else {
                format!("{start} – {end}")
            };
            let count = period["count"].as_u64().unwrap_or_default();
            panel = panel.child(caption(
                format!(
                    "{dates}  ·  {count} {}  ·  {} average  ·  Before refunds",
                    if count == 1 { "purchase" } else { "purchases" },
                    field(period, "average")
                ),
                cx,
            ));
            let mut legend = div().flex_1().min_w(px(215.)).flex().flex_col().gap_1();
            for (i, s) in slices.iter().enumerate() {
                let name = field(s, "name").to_owned();
                let pct = s["share"].as_f64().unwrap_or_default() * 100.;
                let amount = field(s, "amount").to_owned();
                let active = self.selected == Some(i);
                let tint = color(i, cx);
                legend = legend.child(
                    line()
                        .rounded(px(8.))
                        .px_2()
                        .py_1()
                        .when(active, |r| r.bg(Rgba { a: 0.12, ..tint }))
                        .child(div().size(px(9.)).rounded_full().bg(tint).flex_none())
                        .child(
                            div().flex_1().min_w_0().overflow_hidden().child(
                                Button::new(("finance.spending.category", i))
                                    .ghost()
                                    .compact()
                                    .label(name.clone())
                                    .toggled(active)
                                    .accessibility_label(format!(
                                        "{name}, {amount}, {pct:.1} percent, show purchases"
                                    ))
                                    .on_activate(
                                        false,
                                        cx.listener(move |v, _, _, cx| select(v, i, cx)),
                                    ),
                            ),
                        )
                        .child(caption(format!("{pct:.1}%"), cx))
                        .child(
                            div()
                                .min_w(px(76.))
                                .text_right()
                                .font_weight(FontWeight::MEDIUM)
                                .child(amount),
                        ),
                );
            }
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_5()
                    .child(self.donut(period, slices, cx))
                    .child(legend),
            );
            if let Some(s) = self.selected.and_then(|i| slices.get(i)) {
                let mut list = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded(px(10.))
                    .bg(cx.theme().background)
                    .p_3()
                    .child(
                        line().child(heading(field(s, "name").to_owned())).child(
                            Button::new("finance.spending.close")
                                .ghost()
                                .compact()
                                .label("Close")
                                .on_activate(
                                    false,
                                    cx.listener(|v, _, _, cx| {
                                        v.finance.spending.selected = None;
                                        cx.notify();
                                    }),
                                ),
                        ),
                    );
                for r in s["recent"].as_array().into_iter().flatten() {
                    list = list.child(
                        line()
                            .child(caption(day(field(r, "date")), cx).w(px(58.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(field(r, "merchant").to_owned()),
                            )
                            .child(div().child(field(r, "amount").to_owned())),
                    );
                }
                if s["count"].as_u64().unwrap_or_default() > 12 {
                    list = list.child(caption(
                        format!("Latest 12 of {} purchases", s["count"]),
                        cx,
                    ));
                }
                panel = panel.child(list);
            } else {
                panel=panel.child(caption("Select a slice or category to see purchases. Dates end at the latest purchase in the selected month.",cx));
            }
        } else {
            panel = panel.child(caption("No posted purchases for this month.", cx));
        }
        root = root.child(panel);
        let forecast = &data["forecast"];
        if forecast.is_null() {
            return root.child(caption(
                "Upcoming estimates unavailable for this history.",
                cx,
            ));
        }
        let count = forecast["total"].as_u64().unwrap_or_default();
        root = root.child(
            line()
                .flex_wrap()
                .child(heading(if sample {
                    "Coming up · Sample"
                } else {
                    "Coming up"
                }))
                .child(caption(
                    format!(
                        "{} estimated through {}",
                        field(forecast, "amount"),
                        day(field(forecast, "through"))
                    ),
                    cx,
                )),
        );
        let mut row = div().w_full().flex().flex_wrap().gap_3();
        for (i, title) in ["Bills", "Subscriptions", "Repeat purchases"]
            .into_iter()
            .enumerate()
        {
            let mut card = design::card(cx)
                .flex_1()
                .min_w(px(208.))
                .gap_2()
                .child(div().w(px(30.)).h(px(3.)).rounded_full().bg(color(i, cx)))
                .child(heading(title));
            let rows = forecast["cards"][i]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            if rows.is_empty() {
                card = card.child(caption("None in this preview", cx));
            }
            for r in rows {
                card = card.child(
                    div()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .pt_2()
                        .child(caption(day(field(r, "date")), cx))
                        .child(
                            line()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(field(r, "name").to_owned()),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(field(r, "amount").to_owned()),
                                ),
                        ),
                );
            }
            row = row.child(card);
        }
        let note = if count > 8 {
            format!("Showing the next 8 of {count}. ")
        } else {
            String::new()
        };
        root.child(row).child(caption(format!("{note}Next 30 days · Groups and dates are estimated from recurring purchases. Actual charges may vary."),cx))
    }
}
