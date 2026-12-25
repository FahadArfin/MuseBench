//! Visual structure shared by the local Finance overview and first-run view.
use super::*;

// Fine engraved curves fade into the surface, leaving space for the actions.
fn banknote_lines(dark: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, win, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            let span = (width - 340.).clamp(0., width * 0.62);
            if span < 64. { return; }
            let right = bounds.origin.x + bounds.size.width;
            for (layer, color) in [
                if dark { 0x458dff } else { 0x2167ed },
                if dark { 0x58e4de } else { 0x029ba9 },
                if dark { 0xa58bff } else { 0x7959ec },
            ].into_iter().enumerate() {
                for line in 0..24 {
                    let u = line as f32 / 23.;
                    let mut path = PathBuilder::stroke(px(0.9));
                    for step in 0..=112 {
                        let t = step as f32 / 112.;
                        let phase = t * 5.6 + layer as f32 * 0.76 + u * 1.15;
                        let y = 1.12 - t * 0.72 + (0.16 + t * 0.20) * phase.sin()
                            + 0.18 * (u - 0.5) + layer as f32 * 0.065;
                        // Keep the engraving clear of the rounded right corners.
                        let taper = ((t - 0.76) / 0.24).clamp(0., 1.);
                        let y = 0.5 + (y - 0.5) * (1. - 0.4 * taper * taper);
                        let pt = point(right - px(span * (1. - t)), bounds.origin.y + px(height * y));
                        if step == 0 { path.move_to(pt); } else { path.line_to(pt); }
                    }
                    if let Ok(path) = path.build() {
                        let strength = if dark { 0.86 } else { 0.60 };
                        win.paint_path(path, Rgba { a: strength * (0.17 + 0.83 * u), ..rgb(color) });
                    }
                }
            }
        },
    ).absolute().inset_0().size_full()
}

pub(super) fn blue(cx: &App) -> Rgba {
    rgb(if cx.theme().is_dark() {
        0x75b3ff
    } else {
        0x075bcd
    })
}

pub(super) fn surface(cx: &App) -> Rgba {
    rgb(if cx.theme().is_dark() {
        0x202226
    } else {
        0xffffff
    })
}

pub(super) fn card(cx: &App) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded(px(14.))
        .bg(surface(cx))
        .border_1()
        .border_color(cx.theme().border)
}

pub(super) fn green(cx: &App) -> Rgba {
    rgb(if cx.theme().is_dark() {
        0x59dbad
    } else {
        0x007654
    })
}
pub(super) fn red(cx: &App) -> Rgba {
    rgb(if cx.theme().is_dark() {
        0xff9588
    } else {
        0xb23935
    })
}

fn share(label: &str, value: &str, ratio: f64, color: Rgba, cx: &App) -> Div {
    div()
        .flex_1()
        .min_w(px(160.))
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label.to_owned()),
        )
        .child(
            div()
                .text_size(px(19.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(value.to_owned()),
        )
        .child(
            div()
                .w_full()
                .h(px(6.))
                .rounded_full()
                .bg(cx.theme().border)
                .child(
                    div()
                        .h_full()
                        .w(relative(ratio.clamp(0., 1.) as f32))
                        .rounded_full()
                        .bg(color),
                ),
        )
}

pub(super) fn breakdown(report: &Value, cx: &App) -> Div {
    let mut row = div()
        .flex()
        .flex_wrap()
        .gap_4()
        .p_3()
        .rounded(px(14.))
        .bg(surface(cx));
    let income = report["income"].as_i64().unwrap_or_default();
    let spent = report["spending"].as_i64().unwrap_or_default();
    if income > 0 && spent >= 0 {
        let ratio = spent as f64 / income as f64;
        row = row.child(share(
            "Income spent",
            &format!("{:.1}%", ratio * 100.),
            ratio,
            if ratio > 1. { red(cx) } else { blue(cx) },
            cx,
        ));
    }
    if spent > 0 {
        for category in report["categories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|v| v["amountMinor"].as_i64().is_some_and(|a| a > 0))
            .take(3)
        {
            if let (Some(name), Some(value), Some(amount)) = (
                category["category"].as_str(),
                category["formattedAmount"].as_str(),
                category["amountMinor"].as_i64(),
            ) {
                row = row.child(share(
                    name,
                    value,
                    amount as f64 / spent as f64,
                    blue(cx),
                    cx,
                ));
            }
        }
    }
    row
}

pub(super) fn spending_comparison(report: &Value, cx: &App) -> Option<Div> {
    let current = report["spending"].as_i64()?;
    let previous = report["previousSpending"].as_i64()?;
    if previous <= 0 || current < 0 {
        return None;
    }
    let pct = (current as f64 / previous as f64 - 1.) * 100.;
    let (arrow, color) = if current > previous {
        ("↑", red(cx))
    } else if current < previous {
        ("↓", green(cx))
    } else {
        ("→", blue(cx))
    };
    let prior = report["formatted"]["previousSpending"].as_str()?;
    Some(
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .text_sm()
            .child(
                div()
                    .rounded(px(7.))
                    .px_2()
                    .py_1()
                    .bg(Rgba { a: 0.12, ..color })
                    .text_color(color)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{arrow} {:.1}%", pct.abs())),
            )
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Spending vs. last month ({prior}) · Posted so far")),
            ),
    )
}

impl FinanceBrowse {
    pub(super) fn show_onboarding(&self) -> bool {
        !self.busy
            && !self.error
            && !self.requires_reopen
            && !self.reader_stale
            && !self.read_only()
            && self.table.is_none()
            && !self.activity.opened()
            && !self.private_review_visible()
            && !self.banks.active()
            && !self.sources.active_review()
            && !self.period.editing()
            && self.state.as_ref().is_some_and(|s| {
                s["accounts"].as_array().is_some_and(Vec::is_empty)
                    && s["transactionCount"].as_u64() == Some(0)
                    && s.get("budgetCurrencies")
                        .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty))
                    && s["savedProvider"] != true
            })
            && self.owner.is_some()
    }

    pub(super) fn onboarding(
        &self,
        compatibility: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let import = Button::new("startup.finance.csv.open").ghost().h(px(36.)).px_3().rounded_full().label("Import CSV")
            .on_activate(self.busy, cx.listener(|this,_,w,cx|{
                if this.section == super::super::Section::Finance && !this.finance.read_only() {
                    this.finance.start_import_form(w,cx);
                }
            }));
        let dark = cx.theme().is_dark();
        let setup = Button::new("startup.finance.plaid.setup")
            .primary().h(px(36.)).px_4().rounded_full().label("Set up Plaid")
            .on_activate(!self.can_open_settings(), cx.listener(|v, _, w, cx| {
                if v.section == super::super::Section::Finance && v.finance.show_onboarding() {
                    v.finance.open_settings(w, cx);
                }
            }));
        let connect = div().relative().w_full().rounded(px(18.)).overflow_hidden()
            .border_1().border_color(rgb(if dark { 0x28374b } else { 0xd6e4fb }))
            .bg(rgb(if dark { 0x141f30 } else { 0xeff6ff }))
            .child(banknote_lines(dark))
            .child(div().relative().flex().flex_col().gap_4().p_6()
                .child(div().text_size(px(22.)).line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD).child("See your money in one place"))
                .child(div().flex().items_center().flex_wrap().gap_2().child(setup).child(import)));
        let motion = cx.theme().motion.duration_normal;
        let banner = if motion.is_zero() { connect.into_any_element() } else {
            connect.with_animation("finance.connect.enter", Animation::new(motion * 2)
                .with_easing(|t| 1. - (1. - t).powi(3)),
                |el,t| el.relative().top(px(12. * (1. - t))).opacity(t)).into_any_element()
        };
        let header = finance_text("startup.finance.heading", Role::Heading, "Finance")
            .text_size(px(29.)).font_weight(FontWeight::SEMIBOLD);
        let mut hero = card(cx).gap_3().p_5().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .rounded(px(7.))
                        .bg(Rgba {
                            a: 0.13,
                            ..blue(cx)
                        })
                        .px_2()
                        .py_1()
                        .text_color(blue(cx))
                        .text_sm()
                        .child("Sample portfolio · USD"),
                )
                .child(
                    Button::new("startup.finance.example.open")
                        .ghost()
                        .label("Explore sample →")
                        .accessibility_label("Try sample data")
                        .on_activate(
                            self.busy,
                            cx.listener(|v, _, w, cx| v.finance.explore_example(w, cx)),
                        ),
                ),
        );
        if let Some((_, report)) = &self.sample_report {
            let mut metrics = div().flex().flex_wrap().items_center().gap_4();
            for (key, label) in [
                ("netWorth", "Net worth"),
                ("income", "Income"),
                ("spending", "Spending"),
                ("cashFlow", "Cash flow"),
            ] {
                if let Some(value) = report["formatted"][key].as_str() {
                    metrics = metrics.child(div().min_w(px(130.)).flex_1().child(finance_metric(
                        format!("startup.finance.sample.{key}"),
                        label,
                        value,
                        cx,
                    )));
                }
            }
            hero = hero.child(metrics);
            if let Some(comparison) = spending_comparison(report, cx) {
                hero = hero.child(comparison);
            }
            hero = hero
                .child(crate::ordinary_code_view::saved_report_details(
                    report,
                    Some(&mut |_, _| div()),
                ))
                .child(breakdown(report, cx));
        }
        let hero = hero
            .id("startup.finance.onboarding")
            .role(Role::Group)
            .aria_label("Get started with Finance");
        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .pt_3()
            .child(div().w_full().max_w(px(940.)).child(header))
            .child(div().w_full().max_w(px(940.)).child(banner))
            .child(div().w_full().max_w(px(940.)).child(hero));
        if let Some((_, report)) = &self.sample_report {
            body = body.child(div().w_full().max_w(px(940.))
                .child(self.spending.render(&report["spendingCards"], true, cx)));
        }
        let mut guide = card(cx)
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(finance_heading(
                        "startup.finance.guide.heading",
                        "Bank statements",
                        cx,
                    ))
                    .child(
                        Button::new("startup.finance.guide.toggle")
                            .ghost()
                            .compact()
                            .label(if self.csv_guide {
                                "Hide example"
                            } else {
                                "Show CSV example"
                            })
                            .toggled(self.csv_guide)
                            .on_activate(
                                false,
                                cx.listener(|this, _, _, cx| {
                                    this.finance.csv_guide = !this.finance.csv_guide;
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(cx.theme().muted_foreground)
                    .child("Preview transactions before saving them on this device."),
            );
        if self.csv_guide {
            let mut table = div()
                .w_full()
                .rounded(px(9.))
                .overflow_hidden()
                .border_1()
                .border_color(cx.theme().border);
            for (index, fields) in [
                ["Date", "Description", "Amount"],
                ["2026-01-02", "Groceries", "42.50"],
                ["2026-01-03", "Deposit", "-250.00"],
            ]
            .into_iter()
            .enumerate()
            {
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .text_size(px(13.));
                if index == 0 {
                    row = row
                        .bg(cx.theme().background)
                        .font_weight(FontWeight::SEMIBOLD);
                }
                table = table.child(
                    row.child(div().w(px(89.)).child(fields[0]))
                        .child(div().flex_1().min_w_0().child(fields[1]))
                        .child(div().child(fields[2])),
                );
            }
            guide = guide.child(table)
                .child(div().text_size(px(13.)).text_color(cx.theme().muted_foreground)
                    .child("For these rows, choose “Positive amounts are expenses” in the preview. Your bank may use the opposite convention."));
        }
        let tools_toggle = Button::new("startup.finance.onboarding.tools")
            .ghost()
            .compact()
            .label(if self.onboarding_tools {
                "Hide Finance tools"
            } else {
                "Finance tools"
            })
            .toggled(self.onboarding_tools)
            .on_activate(
                false,
                cx.listener(|this, _, _, cx| {
                    this.finance.onboarding_tools = !this.finance.onboarding_tools;
                    cx.notify();
                }),
            );
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(ephemeral_csv::open_button(self, cx).label("Preview CSV without saving"))
            .child(tools_toggle);
        body = body.child(div().w_full().max_w(px(940.)).child(guide.child(actions)));
        if self.onboarding_tools {
            let mut tools = card(cx)
                .child(finance_heading(
                    "startup.finance.tools.heading",
                    "Finance tools",
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(cx.theme().muted_foreground)
                        .child("Browse saved records, manage sources or change your preferences."),
                )
                .child(self.table_controls(cx))
                .child(self.settings_controls(cx))
                .child(self.source_controls(cx))
                .child(self.import_controls(cx))
                .child(self.transfer_controls(cx))
                .child(self.insights_controls(cx))
                .child(self.muse_controls(cx))
                .child(
                    Button::new("startup.finance.refresh")
                        .ghost()
                        .compact()
                        .label("Refresh")
                        .on_activate(
                            self.busy,
                            cx.listener(|this, _, _, cx| this.finance.request(cx)),
                        ),
                );
            if compatibility {
                tools = tools.child(
                    Button::new("startup.finance.full")
                        .label("More Finance tools")
                        .on_activate(
                            self.busy,
                            cx.listener(|this, _, w, cx| this.begin_compatibility(w, cx)),
                        ),
                );
            }
            body = body.child(div().w_full().max_w(px(940.)).child(tools));
        }
        div().w_full().min_h_0().flex_1().flex().flex_col()
            .child(div().id("finance.onboarding.scroll").flex_1().min_h_0().overflow_y_scroll()
                .child(body.pb_5().flex_shrink_0()))
    }
}
