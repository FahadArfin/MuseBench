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

fn billing_group(icon: ShellIcon, title: &'static str, cx: &App) -> Div {
    div().flex().flex_col().min_w_0().gap_3().p_4().rounded(px(17.))
        .border_1().border_color(cx.theme().border).bg(cx.theme().sidebar)
        .child(div().flex().items_center().gap_3()
            .child(div().size(px(32.)).rounded(px(11.)).flex().items_center().justify_center()
                .bg(cx.theme().primary.opacity(0.12))
                .child(Icon::new(icon).size(px(18.)).text_color(cx.theme().primary)))
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title)))
}

fn actions() -> Div {
    div().min_w_0().flex().items_center().flex_wrap().gap_2()
}

fn detail(cx: &App) -> Div {
    div().text_sm().text_color(cx.theme().muted_foreground)
}

fn metric(label: &'static str, value: String, cx: &App) -> Div {
    div().flex().flex_col().gap_1().min_w(px(115.)).flex_1()
        .child(detail(cx).child(label))
        .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(value))
}

fn metric_pair(left: Div, right: Div) -> Div {
    actions().flex_1().min_w(px(245.)).gap_3().child(left).child(right)
}

fn elapsed(seconds: u64) -> String {
    match seconds {
        0..=59 => format!("{seconds}s"),
        60..=3599 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60),
    }
}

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
    #[cfg(all(test, feature = "standalone", debug_assertions))]
    pub(in crate::ordinary_startup_view) fn fixture_usage_tab(&mut self, plans: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.select_billing_tab(if plans { BillingTab::Plans } else { BillingTab::Analytics }, w, cx);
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
            let selected = matches!(id, "ordinary.usage.7d" | "ordinary.usage.30d") && days == day;
            let button = Button::new(id).rounded_full().label(label);
            let button = if selected { button.primary().toggled(true) } else { button.ghost() };
            button.on_activate(
                busy || disabled,
                cx.listener(move |view, _, w, cx| view.read_analytics(day, period, w, cx)),
            )
        };
        let mut tabs = actions().gap_1().p_1().bg(cx.theme().muted).rounded(px(15.));
        for (tab, label) in [(BillingTab::Overview, "Overview"), (BillingTab::Plans, "Plans"), (BillingTab::Analytics, "Analytics")] {
            tabs = tabs.child(Button::new(SharedString::from(format!("ordinary.usage.tab.{label}")))
                .label(label).ghost().rounded(px(11.)).px_3().selected(tab == state.tab).toggled(tab == state.tab)
                .bg(if tab == state.tab { cx.theme().primary.opacity(0.15) } else { cx.theme().muted })
                .text_color(if tab == state.tab { cx.theme().primary } else { cx.theme().muted_foreground })
                .on_activate(busy, cx.listener(move |view, _, window, cx| {
                    view.select_billing_tab(tab, window, cx);
                })));
        }
        let mut panel = div().min_w_0().flex().flex_col().gap_3().child(actions().child(tabs));
        match state.tab {
            BillingTab::Overview => {
                let code = billing_group(ShellIcon::CodeXml, "Muse Code", cx)
                    .child(self.payer_panel(busy, cx))
                    .child(self.billing_account_panel(busy || self.settings_routes.payer.writing, cx));
                panel = panel.child(code);
                let mut voice = billing_group(ShellIcon::Mic, "Voice", cx);
                if self.hosted_voice_selected() {
                    voice = voice.child(detail(cx).child("Hosted voice is separate from Muse Code."));
                } else {
                    voice = match self.saved.profile.voice_budget_status() {
                        Ok(v) => {
                            let cap = v.cap_dollars;
                            let amount = if v.committed_dollars == 0. { "$0.00".to_owned() }
                                else { format!("${:.4}", v.committed_dollars) };
                            let mut group = voice.child(actions().gap_3()
                                .child(metric_pair(metric("Estimated usage", amount, cx),
                                    metric("Profile cap", if cap == 0 { "Paused".into() } else { format!("${cap}") }, cx)))
                                .child(metric_pair(metric("Calls", elapsed(v.call_seconds as u64), cx),
                                    metric("Dictation", elapsed(v.dictation_seconds as u64), cx))));
                            if cap > 0 {
                                let fraction = (v.committed_dollars / f64::from(cap)).clamp(0., 1.) as f32;
                                group = group.child(div().w_full().h(px(5.)).rounded_full().bg(cx.theme().border)
                                    .child(div().h_full().rounded_full().w(relative(fraction)).bg(cx.theme().primary)));
                                if v.warning { group = group.child("At least 80% of the voice budget is in use."); }
                            }
                            group.child(detail(cx).child("Lifetime estimate including reservations. Billed separately from Muse Code."))
                        }
                        Err(error) => voice.child(error),
                    };
                }
                panel = panel.child(voice);
                #[cfg(feature = "standalone")]
                {
                    panel = panel.child(self.billing_statement_panel(busy,cx));
                    if !state.checkout_notice.is_empty() { panel = panel.child(state.checkout_notice.clone()); }
                }
                return panel;
            }
            BillingTab::Plans => {
                panel = panel.child(detail(cx).child("Compare Muse Code allowances"));
                for (index, (name, allowance, description)) in PLANS.into_iter().enumerate() {
                    let selected = index == state.selected_plan;
                    let marker = div().size(px(16.)).rounded_full().border_1()
                        .border_color(if selected { cx.theme().primary } else { cx.theme().muted_foreground })
                        .flex().items_center().justify_center()
                        .when(selected, |m| m.child(div().size(px(8.)).rounded_full().bg(cx.theme().primary)));
                    let text = div().flex_1().min_w_0().flex().flex_col().gap_1()
                        .child(actions().justify_between()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                            .child(div().id(("ordinary.usage.plan.allowance", index)).role(Role::Label)
                                .aria_value(allowance.to_owned()).text_sm().text_color(cx.theme().primary).child(allowance)))
                        .child(detail(cx).child(description));
                    panel = panel.child(Button::new(("ordinary.usage.plan", index))
                        .ghost().w_full().h(px(82.)).px_4().rounded(px(15.)).border_1()
                        .border_color(if selected { cx.theme().primary } else { cx.theme().border })
                        .bg(if selected { cx.theme().primary.opacity(0.08) } else { cx.theme().sidebar })
                        .selected(selected).toggled(selected)
                        .accessibility_label(format!("{name}, {allowance}. {description}"))
                        .child(div().w_full().flex().gap_3().items_center().child(marker).child(text))
                        .on_activate(busy, cx.listener(move |view, _, _, cx| {
                            view.settings_routes.analytics.selected_plan = index;
                            cx.notify();
                        })));
                }
                panel = panel.child(detail(cx).child("Confirm your plan and regional price at Meta checkout."));
                let mut links = actions();
                #[cfg(feature = "standalone")]
                {
                    use crate::webview::billing::Destination;
                    links = links.child(Button::new("ordinary.billing.subscribe").primary().rounded_full()
                        .label("Continue to Meta").on_activate(busy, cx.listener(|v, _, _, cx| {
                            v.open_billing_checkout(Destination::Subscriptions, cx);
                        })));
                    if !state.checkout_notice.is_empty() { panel = panel.child(state.checkout_notice.clone()); }
                }
                let fallback = if state.last_api_checkout { "https://dev.meta.ai/billing/" } else { "https://accountscenter.meta.com/" };
                for (id, label, url) in [
                    ("ordinary.usage.plan.details", "Plan details", "https://dev.meta.ai/docs/muse-code/subscriptions"),
                    ("ordinary.usage.plan.browser", "Open in browser", fallback),
                ] {
                    links = links.child(Button::new(id).ghost().rounded_full().label(label).on_activate(busy,
                        cx.listener(move |_, _, _, cx| cx.open_url(url))));
                }
                return panel.child(links);
            }
            BillingTab::Analytics => {}
        }
        panel = panel
            .child(detail(cx).child("Activity on this device · UTC"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(control("ordinary.usage.7d", "7d", false, 7, 0, cx))
                    .child(control("ordinary.usage.30d", "30d", false, 30, 0, cx))
                    .child(control(
                        "ordinary.usage.previous",
                        "Previous",
                        offset >= 52,
                        days,
                        offset.saturating_add(1),
                        cx,
                    ))
                    .child(control(
                        "ordinary.usage.next",
                        "Next",
                        offset == 0,
                        days,
                        offset.saturating_sub(1),
                        cx,
                    ))
                    .child(control(
                        "ordinary.usage.refresh",
                        "Refresh",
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
        let empty = c.messages + c.tools + c.agents + c.skills == 0;
        let mut overview = billing_group(ShellIcon::LayoutDashboard, "Activity", cx)
            .child(detail(cx).child(format!("{} – {} (UTC)", &data.start[..10], &data.end[..10])));
        if empty {
            overview = overview.child("No activity recorded for this period.");
        } else {
            overview = overview.child(chart);
        }
        panel = panel.child(overview.child(div().id("ordinary.usage.totals")
            .role(Role::Group).aria_label(summary).flex().flex_wrap().gap_3()
            .child(metric_pair(metric("Messages", c.messages.to_string(), cx),
                metric("Tool calls", c.tools.to_string(), cx)))
            .child(metric_pair(metric("Agent activities", c.agents.to_string(), cx),
                metric("Skill reads", c.skills.to_string(), cx)))));
        if empty && data.top_chats.is_empty() && data.tools.is_empty() && data.skills.is_empty() {
            return panel.child(detail(cx).child(data.coverage));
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
        panel = panel.child(div().font_weight(FontWeight::SEMIBOLD).child("Top chats"));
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
