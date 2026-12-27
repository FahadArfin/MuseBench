use super::*;
use gpui_kit::component::Selectable;
use musebench_platform::ordinary_profile::SavedUsageAnalytics;
use std::time::{Duration, Instant};
#[path = "ordinary_billing_payer.rs"]
pub(super) mod payer;
#[path = "ordinary_billing_account.rs"]
pub(super) mod account;
#[cfg(feature = "standalone")]
#[path = "ordinary_billing_statement.rs"]
pub(super) mod statement;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum BillingTab {
    #[default]
    Overview,
    Plans,
    Analytics,
}

// The local plan comparison follows src/shared/billing-plans.mjs.
// Regional price and eligibility are supplied by the provider at checkout.
const PLANS: [(&str, &str, &str); 4] = [
    ("Everyday Usage", "Everyday coding", "Muse Spark, Muse Wonder and Muse Image for regular projects."),
    ("High Usage", "5× Everyday usage", "More room for daily coding and multimodal inputs."),
    ("Power Usage", "20× Everyday usage", "Includes Muse Wonder Full, with higher file uploads."),
    ("Maximum Usage", "80× Everyday usage", "The largest plan allowance, including Muse Wonder Full."),
];

#[derive(Default)]
pub(super) struct AnalyticsPane {
    tab: BillingTab,
    selected_plan: usize,
    checkout_notice: String,
    last_api_checkout: bool,
    request: u64,
    days: u8,
    offset: u8,
    loading: bool,
    details: bool,
    more: bool,
    data: Option<SavedUsageAnalytics>,
}
impl AnalyticsPane {
    pub(super) fn leave(&mut self) {
        let request = self.request.wrapping_add(1);
        *self = Self {
            request,
            ..Default::default()
        };
    }
}
fn activity_trend(values: Vec<u64>, color: u32, label: String, grid: gpui_kit::Hsla) -> impl IntoElement {
    use gpui_kit::{canvas, point, PathBuilder};
    let peak = values.iter().copied().max().unwrap_or(0).max(1) as f32;
    let graph = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let at = |x: f32, y: f32| point(
                bounds.origin.x + bounds.size.width * x,
                bounds.origin.y + bounds.size.height * (y / 110.0),
            );
            let mut guides = PathBuilder::stroke(px(1.));
            for y in [10., 55., 100.] {
                guides.move_to(at(0., y));
                guides.line_to(at(1., y));
            }
            if let Ok(path) = guides.build() { window.paint_path(path, grid); }
            let mut line = PathBuilder::stroke(px(2.));
            let intervals = values.len().saturating_sub(1).max(1) as f32;
            for (i, &count) in values.iter().enumerate() {
                let position = at(i as f32 / intervals, 100. - 85. * count as f32 / peak);
                if i == 0 { line.move_to(position); } else { line.line_to(position); }
            }
            if let Ok(path) = line.build() { window.paint_path(path, rgb(color)); }
        },
    ).size_full();
    div().id(("ordinary.usage.trend", color as usize)).role(Role::Image).aria_label(label).h(px(120.)).w_full().child(graph)
}

impl OrdinaryStartupView {
    #[cfg(feature = "standalone")]
    pub(in crate::ordinary_startup_view) fn finish_billing_windows(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(owner) = &mut self.billing_windows else { return true; };
        if owner.close_all(cx) {
            self.billing_windows = None;
            return true;
        }
        self.status = "Waiting for checkout windows to close.".into();
        if !self.billing_close_pending {
            self.billing_close_pending = true;
            cx.spawn_in(window, async move |view, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    let Ok(done) = view.update_in(cx, |view, window, cx| {
                        if view.billing_windows.as_mut().is_some_and(|owner| !owner.close_all(cx)) { return false; }
                        view.billing_windows = None;
                        view.billing_close_pending = false;
                        if view.allow_native_close(window, cx) { window.remove_window(); }
                        true
                    }) else { return; };
                    if done { return; }
                }
            }).detach();
        }
        cx.notify();
        false
    }
    fn read_analytics(&mut self, days: u8, offset: u8, w: &mut Window, cx: &mut Context<Self>) {
        if self.selected_settings_category() != Some("billing")
            || self.busy()
            || !matches!(days, 7 | 30)
            || offset > 52
        {
            return;
        }
        let profile = self.saved.profile.clone();
        let state = &mut self.settings_routes.analytics;
        state.tab = BillingTab::Analytics;
        let request = state.request.wrapping_add(1);
        if days != state.days {
            state.more = false;
        }
        state.request = request;
        state.days = days;
        state.offset = offset;
        state.data = None;
        state.loading = true;
        let work = cx.background_executor().spawn(async move {
            SavedUsageAnalytics::read(
                profile,
                days,
                offset,
                Instant::now() + Duration::from_secs(8),
            )
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = work.await;
            let _ = view.update_in(cx, |view, _, cx| {
                let state = &mut view.settings_routes.analytics;
                if request == state.request {
                    state.loading = false;
                    state.data = result.ok();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    #[cfg(feature = "standalone")]
    fn open_billing_checkout(&mut self, destination: crate::webview::billing::Destination, cx:&mut Context<Self>) {
        use crate::webview::billing::{BillingWindows,Destination};
        let owner = self.billing_windows.get_or_insert_with(|| BillingWindows::new(self.saved.profile.clone()));
        let pane = &mut self.settings_routes.analytics;
        pane.last_api_checkout = destination == Destination::ApiBilling;
        pane.checkout_notice = match owner.open(destination,cx) {
            Ok(()) if destination == Destination::Subscriptions => format!("Choose Muse Code and {} in Meta Accounts Center.",PLANS[pane.selected_plan].0),
            Ok(()) => "Manage your API payments in the Meta billing window.".into(),
            Err(message) => message,
        };
        cx.notify();
    }
    pub(in crate::ordinary_startup_view) fn open_chat_account(
        &mut self, sign_in: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let from_chat = self.section == Section::Code;
        if !self.select_settings_category("billing", window, cx) { return; }
        self.select_billing_tab(BillingTab::Overview, window, cx);
        if sign_in {
            self.begin_code_sign_in(from_chat, cx);
        }
        // The draft check just verified this installation. Reacquire it under
        // the settings window's own lifetime, without starting a login or
        // changing the selected billing method.
        if sign_in && self.settings_routes.account.payer_cli().is_none() {
            self.discover_billing_cli(window, cx);
        }
    }

    #[cfg(all(test, feature = "standalone", debug_assertions))]
    pub(in crate::ordinary_startup_view) fn fixture_sign_in_ready(&self) -> bool {
        self.selected_settings_category() == Some("billing")
            && self.settings_routes.payer.onboarding.is_some()
            && self.settings_routes.payer.review.is_some()
            && self.settings_routes.account.payer_cli().is_some()
            && !self.settings_routes.account.running()
    }

    pub(super) fn open_billing_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalidate_cli_account_snapshots();
        if self.settings_routes.analytics.tab != BillingTab::Overview { return; }
        self.load_payer(cx);
        #[cfg(feature = "standalone")] {
            self.watch_billing_statement(window,cx);
            if self.billing_windows.is_some() { self.refresh_billing_statement(cx); }
        }
        #[cfg(not(feature = "standalone"))]
        let _ = window;
    }
    fn select_billing_tab(&mut self, tab: BillingTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_routes.payer.writing || self.settings_routes.analytics.tab == tab { return; }
        self.settings_routes.account.leave();
        self.settings_routes.payer.leave();
        #[cfg(feature = "standalone")]
        self.settings_routes.statement.leave();
        self.settings_routes.analytics.leave();
        if tab == BillingTab::Analytics {
            self.read_analytics(7, 0, window, cx);
        } else {
            self.settings_routes.analytics.tab = tab;
            if tab == BillingTab::Overview { self.open_billing_overview(window,cx); }
            cx.notify();
        }
    }
    pub(super) fn analytics_panel(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.settings_routes.analytics;
        let days = if state.days == 30 { 30 } else { 7 };
        let offset = state.offset;
        let control = |id: &'static str,
                       label: &'static str,
                       disabled: bool,
                       day: u8,
                       period: u8,
                       cx: &mut Context<Self>| {
            Button::new(id).label(label).on_activate(
                busy || disabled,
                cx.listener(move |view, _, w, cx| view.read_analytics(day, period, w, cx)),
            )
        };
        let mut tabs = div().flex().gap_2();
        for (tab, label) in [(BillingTab::Overview, "Overview"), (BillingTab::Plans, "Plans"), (BillingTab::Analytics, "Analytics")] {
            tabs = tabs.child(Button::new(SharedString::from(format!("ordinary.usage.tab.{label}")))
                .label(label).selected(tab == state.tab)
                .on_activate(busy, cx.listener(move |view, _, window, cx| {
                    view.select_billing_tab(tab, window, cx);
                })));
        }
        let mut panel = div().flex().flex_col().gap_2().child(tabs);
        match state.tab {
            BillingTab::Overview => {
                panel = panel.child(self.payer_panel(busy, cx)).child(self.billing_account_panel(busy || self.settings_routes.payer.writing, cx));
                if self.hosted_voice_selected() {
                    panel = panel.child(div().mt_3().child("Hosted voice · Separate from Muse Code"));
                } else {
                panel = panel.child(div().mt_3().font_weight(FontWeight::SEMIBOLD).child("Voice API · Profile estimate"));
                panel = match self.saved.profile.voice_budget_status() {
                    Ok(voice) => panel.child(format!("${:.4} estimated or reserved of ${} cap · Calls {}s · Dictation {}s{}",
                        voice.committed_dollars, voice.cap_dollars, voice.call_seconds, voice.dictation_seconds,
                        if voice.warning { " · 80% warning" } else { "" }))
                        .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Lifetime local estimate, including active or interrupted reservations. Rates version 2026-12. Separate from subscription usage and provider charges.")),
                    Err(error) => panel.child(error),
                };
                }
                #[cfg(feature = "standalone")]
                {
                    use crate::webview::billing::Destination;
                    panel = panel.child(Button::new("ordinary.billing.overview.manage")
                        .label("Manage plan").on_activate(busy,cx.listener(|v,_,_,cx|v.open_billing_checkout(Destination::Subscriptions,cx))))
                        .child(self.billing_statement_panel(busy,cx))
                        .child(Button::new("ordinary.billing.overview.payments")
                        .label("Meta billing").on_activate(busy,cx.listener(|v,_,_,cx|v.open_billing_checkout(Destination::ApiBilling,cx))));
                    if !state.checkout_notice.is_empty() { panel = panel.child(state.checkout_notice.clone()); }
                }
                return panel;
            }
            BillingTab::Plans => {
                panel = panel.child("Choose your Muse Code plan");
                for (index, (name, allowance, description)) in PLANS.into_iter().enumerate() {
                    panel = panel.child(div().flex().flex_col()
                        .child(Button::new(("ordinary.usage.plan", index)).label(name)
                            .selected(index == state.selected_plan)
                            .on_activate(busy, cx.listener(move |view, _, _, cx| {
                                view.settings_routes.analytics.selected_plan = index;
                                cx.notify();
                            })))
                        .child(div().id(("ordinary.usage.plan.allowance", index)).role(Role::Label)
                            .aria_value(allowance.to_owned()).child(allowance))
                        .child(description));
                }
                panel = panel.child("Prices and availability vary by region. Meta confirms your selection and price at checkout.");
                #[cfg(feature = "standalone")]
                {
                    use crate::webview::billing::Destination;
                    for (id, label, destination) in [
                        ("ordinary.billing.subscribe", "Continue to Meta checkout", Destination::Subscriptions),
                        ("ordinary.billing.manage", "Manage subscription", Destination::Subscriptions),
                        ("ordinary.billing.payments", "Open API payments", Destination::ApiBilling),
                    ] {
                        panel = panel.child(Button::new(id).label(label).on_activate(busy, cx.listener(move |v, _, _, cx| {
                            v.open_billing_checkout(destination, cx);
                        })));
                    }
                    if !state.checkout_notice.is_empty() { panel = panel.child(state.checkout_notice.clone()); }
                }
                let fallback = if state.last_api_checkout { "https://dev.meta.ai/billing/" } else { "https://accountscenter.meta.com/" };
                for (id, label, url) in [
                    ("ordinary.usage.plan.details", "Plan details", "https://dev.meta.ai/docs/muse-code/subscriptions"),
                    ("ordinary.usage.plan.browser", "Open in browser", fallback),
                ] {
                    panel = panel.child(Button::new(id).label(label).on_activate(busy,
                        cx.listener(move |_, _, _, cx| cx.open_url(url))));
                }
                return panel;
            }
            BillingTab::Analytics => {}
        }
        panel = panel
            .child("Activity history")
            .child("Counts reflect activity recorded on this device. Dates are in UTC.")
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(control("ordinary.usage.7d", "7d", false, 7, 0, cx))
                    .child(control("ordinary.usage.30d", "30d", false, 30, 0, cx))
                    .child(control(
                        "ordinary.usage.previous",
                        "Previous analytics period",
                        offset >= 52,
                        days,
                        offset.saturating_add(1),
                        cx,
                    ))
                    .child(control(
                        "ordinary.usage.next",
                        "Next analytics period",
                        offset == 0,
                        days,
                        offset.saturating_sub(1),
                        cx,
                    ))
                    .child(control(
                        "ordinary.usage.refresh",
                        "Refresh analytics",
                        state.loading,
                        days,
                        offset,
                        cx,
                    )),
            );
        let Some(data) = &state.data else {
            return panel.child(if state.loading {
                "Loading activity…"
            } else {
                "Could not load local activity. Try refreshing."
            });
        };
        let counts = |m, t, a, s| {
            format!("{m} messages · {t} tool calls · {a} sub-agent activities · {s} skill reads")
        };
        let maximum = data
            .daily
            .iter()
            .map(|day| {
                let c = &day.counts;
                c.messages + c.tools + c.agents + c.skills
            })
            .max()
            .unwrap_or(0)
            .max(1);
        let chart = div()
            .id("ordinary.usage.chart")
            .role(Role::Image)
            .aria_label(
                "Daily recorded activity. Exact counts are available in daily totals below.",
            )
            .h(px(100.))
            .w_full()
            .flex()
            .items_end()
            .gap_1()
            .children(data.daily.iter().map(|day| {
                let c = &day.counts;
                let series = [
                    (c.messages, 0x5294ed),
                    (c.tools, 0xf6a35b),
                    (c.agents, 0x70ce94),
                    (c.skills, 0xcf8ae4),
                ];
                div().flex_1().min_w_0().flex().flex_col().children(
                    series
                        .into_iter().rev()
                        .filter(|(n, _)| *n > 0)
                        .map(|(n, color)| {
                            div()
                                .w_full()
                                .h(px(100. * n as f32 / maximum as f32))
                                .bg(rgb(color))
                        }),
                )
            }));
        let c = &data.totals;
        let summary = counts(c.messages, c.tools, c.agents, c.skills);
        panel = panel
            .child(format!("{} – {} (UTC)", &data.start[..10], &data.end[..10]))
            .child(chart)
            .child(
                div()
                    .id("ordinary.usage.totals")
                    .role(Role::Label)
                    .aria_value(summary.clone())
                    .child(summary),
            );
        if c.messages + c.tools + c.agents + c.skills == 0 {
            panel = panel.child("No recorded activity in this period.");
        }
        panel = panel.child(
            Button::new("ordinary.usage.daily")
                .label(if state.details {
                    "Hide daily totals"
                } else {
                    "Daily totals"
                })
                .on_activate(
                    busy,
                    cx.listener(|view, _, _, cx| {
                        let s = &mut view.settings_routes.analytics;
                        s.details = !s.details;
                        cx.notify();
                    }),
                ),
        );
        if state.details {
            for day in &data.daily {
                let c = &day.counts;
                panel = panel.child(format!(
                    "{}   {}",
                    day.date,
                    counts(c.messages, c.tools, c.agents, c.skills)
                ));
            }
        }
        panel = panel.child("Top chats");
        if data.top_chats.is_empty() {
            panel = panel.child("No chats recorded.");
        }
        for chat in data.top_chats.iter().take(if state.more { 50 } else { 5 }) {
            let c = &chat.counts;
            panel = panel.child(format!(
                "{}   {}",
                chat.title,
                counts(c.messages, c.tools, c.agents, c.skills)
            ));
        }
        if data.top_chats.len() > 5 {
            panel = panel.child(
                Button::new("ordinary.usage.more")
                    .label(if state.more { "Show less" } else { "Show more" })
                    .on_activate(
                        busy,
                        cx.listener(|view, _, _, cx| {
                            let s = &mut view.settings_routes.analytics;
                            s.more = !s.more;
                            cx.notify();
                        }),
                    ),
            );
        }
        for (label, series_name, entries, total, color, values) in [
            ("Tool calls observed", "Tool calls", &data.tools, c.tools, 0xf6a35b,
                data.daily.iter().map(|day| day.counts.tools).collect()),
            ("Confirmed skill reads", "Skill reads", &data.skills, c.skills, 0xcf8ae4,
                data.daily.iter().map(|day| day.counts.skills).collect()),
        ] {
            panel = panel.child(label).child(total.to_string())
                .child(activity_trend(values, color, format!("{series_name}: {total} recorded in this period"), cx.theme().border))
                .child(div().flex().justify_between()
                    .child(data.start[..10].to_owned()).child(data.end[..10].to_owned()));
            if entries.is_empty() {
                panel = panel.child("No recorded activity");
            }
            for entry in entries {
                panel = panel.child(format!("{}   {}", entry.name, entry.count));
            }
        }
        panel.child(data.coverage)
    }
}
