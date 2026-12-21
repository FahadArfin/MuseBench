use super::*;
use crate::accessibility::DirectControlActivation;

// The same default mascot used by the original profile when no account is available.
pub(super) mod mascot {
    use super::*;
    include!("ordinary_personal_mascots.rs");
    pub(in super::super) fn avatar(index: u8) -> Arc<Image> {
        static AVATARS: [std::sync::OnceLock<Arc<Image>>;12]=[const{std::sync::OnceLock::new()};12];
        AVATARS[index as usize].get_or_init(||preset(index)).clone()
    }
}

fn heading(id: &'static str, title: &'static str, cx: &App) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Heading)
        .aria_label(title)
        .text_size(px(17.))
        .font_weight(FontWeight::BOLD)
        .text_color(cx.theme().foreground)
        .child(title)
}

fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(13.))
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

fn date_label(date: &str) -> String {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|d| d.format("%b %-d, %Y").to_string())
        .unwrap_or_else(|_| date.to_owned())
}

fn detail(period: Period, review: &Review, selected: usize) -> String {
    if period == Period::Daily {
        return review
            .stats
            .days
            .get(selected)
            .map(|day| {
                let value = if day.future {
                    "Future date".to_owned()
                } else {
                    format!(
                        "{} {} started",
                        day.count,
                        if day.count == 1 { "chat" } else { "chats" }
                    )
                };
                format!("{} · {value}", date_label(&day.date))
            })
            .unwrap_or_default();
    }
    review
        .stats
        .weeks
        .get(selected)
        .map(|week| {
            let count = if period == Period::Cumulative {
                week.cumulative
            } else {
                week.count
            };
            let suffix = if period == Period::Cumulative {
                " cumulative"
            } else {
                ""
            };
            format!(
                "Week of {} · {count}{suffix} {}",
                date_label(&week.date),
                if count == 1 { "chat" } else { "chats" }
            )
        })
        .unwrap_or_default()
}

pub(super) fn initial_selection(period: Period, review: &Review) -> usize {
    if period == Period::Daily {
        review
            .stats
            .days
            .iter()
            .rposition(|day| !day.future)
            .unwrap_or(0)
    } else {
        review.stats.weeks.len().saturating_sub(1)
    }
}

fn move_selection(
    view: &mut OrdinaryStartupView,
    event: &KeyDownEvent,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let key = &event.keystroke;
    if key.modifiers.control
        || key.modifiers.alt
        || key.modifiers.platform
        || event.prefer_character_input
    {
        return;
    }
    let pane = &mut view.profile_activity;
    let Some(review) = &pane.review else { return };
    let count = if pane.period == Period::Daily {
        review.stats.days.len()
    } else {
        review.stats.weeks.len()
    };
    if count == 0 {
        return;
    }
    let current = pane.selected.min(count - 1);
    let stride = if pane.period == Period::Daily { 7 } else { 1 };
    let next = match key.key.as_str() {
        "left" => current.saturating_sub(stride),
        "right" => (current + stride).min(count - 1),
        "up" if pane.period == Period::Daily => {
            current.saturating_sub(usize::from(current % 7 != 0))
        }
        "down" if pane.period == Period::Daily => {
            (current + usize::from(current % 7 != 6)).min(count - 1)
        }
        "home" => 0,
        "end" => count - 1,
        _ => return,
    };
    pane.selected = next;
    cx.stop_propagation();
    cx.notify();
}

fn choose_period(
    view: &mut OrdinaryStartupView,
    period: Period,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let pane = &mut view.profile_activity;
    if pane.period == period {
        return;
    }
    pane.period = period;
    if let Some(review) = &pane.review {
        pane.selected = initial_selection(period, review);
    }
    cx.notify();
}

fn period_tab(
    period: Period,
    selected: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let (id, label) = match period {
        Period::Daily => ("ordinary.profile.period.day", "Daily"),
        Period::Weekly => ("ordinary.profile.period.week", "Weekly"),
        Period::Cumulative => ("ordinary.profile.period.sum", "Cumulative"),
    };
    let theme = cx.theme().clone();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .aria_selected(selected)
        .focusable()
        .child(label)
        .tab_stop(true)
        .cursor_pointer()
        .rounded_md()
        .px(px(10.))
        .py(px(6.))
        .text_size(px(13.))
        .text_color(if selected {
            theme.foreground
        } else {
            theme.muted_foreground
        })
        .bg(if selected {
            theme.muted
        } else {
            theme.background
        })
        .focus_visible(|s| s.border_1().border_color(theme.ring))
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                choose_period(view, period, cx);
            }
        }))
        .on_control_click(
            false,
            cx.listener(move |view, _, _, cx| choose_period(view, period, cx)),
        )
}

fn open_project(
    view: &mut OrdinaryStartupView,
    id: &str,
    w: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    if view.section == Section::Profile
        && !view.busy()
        && view
            .profile_activity
            .review
            .as_ref()
            .is_some_and(|r| r.ranked.iter().any(|p| p.id == id))
    {
        view.navigate_saved(navigation::Action::Project(id.to_owned()), w, cx);
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn local_avatar(&self, size: f32) -> impl IntoElement {
        img(mascot::avatar(self.profile_activity.card.saved().avatar)).w(px(size)).h(px(size)).flex_shrink_0()
    }
}

// Small original landscape thumbnails. The palette is stable when projects
// change rank. Only fixed colors and coordinates enter the SVG.
fn project_art(name: &str) -> Div {
    const PALETTES: [(&str,&str,&str,&str);6] = [
        ("38489b","86cafa","335592","173169"),
        ("8243ad","ffbbaf","b06eb4","553275"),
        ("057e89","9eecc6","288d88","07525e"),
        ("404398","c2a9ff","7272c5","353574"),
        ("c05855","ffd48b","db815c","893f50"),
        ("32508b","92e2e3","4184ab","204971"),
    ];
    type Cover = std::sync::OnceLock<Arc<Image>>;
    static COVERS: [Cover; 6] = [const { Cover::new() }; 6];
    let i = name.bytes().fold(0usize, |a,b| (a*31+b as usize)%PALETTES.len());
    let art = COVERS[i].get_or_init(|| {
        let (sky,horizon,ridge,front)=PALETTES[i];
        let sun = [110,41,100,65,108,47][i];
        let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="172" viewBox="0 0 144 96">
<defs><linearGradient id="sky" x2="0" y2="1"><stop stop-color="#{sky}"/><stop offset="1" stop-color="#{horizon}"/></linearGradient></defs>
<path fill="url(#sky)" d="M0 0h144v96H0z"/>
<circle cx="{sun}" cy="37" r="21" fill="#ffefd0" opacity=".15"/>
<circle cx="{sun}" cy="37" r="14" fill="#fff3d8"/>
<path fill="#fff" d="m21 17 1-4 1 4 4 1-4 1-1 4-1-4-4-1zM78 12h2v2h-2zM37 31h2v2h-2z"/>
<path fill="#{ridge}" d="M0 58 31 36 67 62 95 47 144 69V96H0z"/>
<path fill="#{front}" d="M0 65Q40 56 76 76L144 49V96H0z"/>
<path fill="#{ridge}" opacity=".6" d="M0 89Q39 72 77 87T144 72V96H0z"/>
</svg>"##);
        Arc::new(Image::from_bytes(ImageFormat::Svg,svg.into_bytes()))
    });
    div().w(px(66.)).h(px(44.)).flex_shrink_0().rounded_md().overflow_hidden()
        .child(img(art.clone()).w(px(66.)).h(px(44.)))
}

fn project_card(
    project: &model::Project,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let id = project.id.clone();
    let key_id = id.clone();
    let name = project.name.replacen(" · tutorial", "", 1);
    let count = project.chats;
    let caption = format!("{count} {}", if count == 1 { "chat" } else { "chats" });
    let theme = cx.theme().clone();
    let label = format!("Open {name}, {caption}");
    let mut card = div()
        .id(SharedString::from(format!("ordinary.profile.project.{id}")))
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .flex_1().min_w(px(204.)).max_w(px(366.))
        .flex().items_center().gap_3()
        .p(px(10.)).rounded_xl()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .hover(|s| s.bg(theme.muted).border_color(theme.muted_foreground))
        .focus_visible(|s| s.border_color(theme.ring))
        .child(project_art(&name))
        .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).truncate().child(name))
            .child(note(caption,cx)))
        .child(gpui_kit::component::Icon::new(ShellIcon::ChevronRight).size(px(15.)).text_color(theme.muted_foreground))
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, w, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                open_project(view, &key_id, w, cx);
            }
        }))
        .on_control_click(
            busy,
            cx.listener(move |view, _, w, cx| open_project(view, &id, w, cx)),
        );
    if busy {
        card = card.cursor_default();
    } else {
        card = card.focusable().tab_stop(true);
    }
    card
}

fn activity_chart(
    review: &Review,
    pane: &Pane,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let mut chart = div()
        .id("ordinary.profile.chart.focus")
        .role(Role::Group)
        .aria_label("Chat activity chart. Use arrow keys to explore dates, Home for the first and End for the last.")
        .aria_value(detail(pane.period, review, pane.selected))
        .w_full()
        .min_w(px(580.))
        .flex()
        .flex_col()
        .gap_2()
        .focus_visible(|s| s.border_1().border_color(theme.ring))
        .on_key_down(
            cx.listener(|view, event: &KeyDownEvent, _, cx| move_selection(view, event, cx)),
        );
    if let Some(focus) = &pane.chart_focus {
        chart = chart.track_focus(&crate::accessibility::tab_target(focus, true));
    }
    let mut plot = div().flex().w_full().gap(px(3.)).items_end();
    let daily = pane.period == Period::Daily;
    if daily {
        let max = review
            .stats
            .days
            .iter()
            .map(|d| d.count)
            .max()
            .unwrap_or(1)
            .max(1);
        for (week_index, week) in review.stats.days.chunks_exact(7).enumerate() {
            let mut column = div().flex_1().min_w_0().flex().flex_col().gap(px(3.));
            for (day_index, day) in week.iter().enumerate() {
                let index = week_index * 7 + day_index;
                let color = if day.count == 0 {
                    theme.muted
                } else {
                    theme
                        .primary
                        .opacity(0.35 + 0.65 * day.count as f32 / max as f32)
                };
                let label = detail(pane.period, review, index);
                let cell = div()
                    .id(("ordinary.profile.day", index))
                    .role(Role::Button)
                    .aria_selected(pane.selected == index)
                    .aria_label(label)
                    .tab_stop(false)
                    .cursor_pointer()
                    .w_full()
                    .aspect_ratio(1.)
                    .rounded_sm()
                    .bg(color)
                    .border_1()
                    .border_color(if pane.selected == index {
                        theme.foreground
                    } else {
                        color
                    })
                    .on_control_click(
                        false,
                        cx.listener(move |view, _, w, cx| {
                            view.profile_activity.selected = index;
                            if let Some(focus) = &view.profile_activity.chart_focus {
                                focus.focus(w, cx);
                            }
                            cx.notify();
                        }),
                    );
                column = column.child(cell);
            }
            plot = plot.child(column);
        }
    } else {
        let value = |week: &model::Week| {
            if pane.period == Period::Cumulative {
                week.cumulative
            } else {
                week.count
            }
        };
        let max = review
            .stats
            .weeks
            .iter()
            .map(value)
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        for (index, week) in review.stats.weeks.iter().enumerate() {
            let count = value(week);
            let height = (110. * count as f32 / max).max(3.);
            let label = detail(pane.period, review, index);
            plot = plot.child(
                div()
                    .id(("ordinary.profile.week", index))
                    .role(Role::Button)
                    .aria_selected(pane.selected == index)
                    .aria_label(label)
                    .tab_stop(false)
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .h(px(112.))
                    .flex()
                    .items_end()
                    .on_control_click(
                        false,
                        cx.listener(move |view, _, w, cx| {
                            view.profile_activity.selected = index;
                            if let Some(focus) = &view.profile_activity.chart_focus {
                                focus.focus(w, cx);
                            }
                            cx.notify();
                        }),
                    )
                    .child(div().w_full().h(px(height)).rounded_sm().bg(
                        if pane.selected == index {
                            theme.foreground
                        } else {
                            theme.primary
                        },
                    )),
            );
        }
    }
    chart = chart.child(plot);
    let mut months = div()
        .w_full()
        .flex()
        .justify_between()
        .text_size(px(11.))
        .text_color(theme.muted_foreground);
    let mut previous_month = None;
    for week in &review.stats.weeks {
        if let Ok(date) = chrono::NaiveDate::parse_from_str(&week.date, "%Y-%m-%d") {
            use chrono::Datelike;
            let month = (date.year(), date.month());
            if previous_month != Some(month) {
                months = months.child(date.format("%b").to_string());
                previous_month = Some(month);
            }
        }
    }
    chart.child(months)
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn render_profile_activity(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pane = &self.profile_activity;
        let theme = cx.theme().clone();
        let identity = pane.card.saved();
        let hero = div().w_full().flex().flex_wrap().items_center().gap_4()
            .p_3()
            .child(img(mascot::avatar(pane.card.preview_avatar())).size(px(56.)).flex_shrink_0())
            .child(div().flex_1().min_w(px(135.)).flex().flex_col().gap_1()
                .child(div().id("ordinary.profile.heading").role(Role::Heading)
                    .aria_label("Your profile").text_size(px(24.)).font_weight(FontWeight::BOLD)
                    .text_color(theme.foreground).child(identity.title("Your profile")))
                .child(note("Muse Code on this device",cx)));
        let mut content = div()
            .w_full()
            .max_w(px(760.))
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .pb_8()
            .child(self.profile_header(hero,busy,cx))
            .child(self.profile_showcase(busy,cx));
        let Some(review) = &pane.review else {
            let message = if pane.loading {
                "Loading saved chat activity…"
            } else {
                "Saved chat activity could not be read."
            };
            return div()
                .id("ordinary.profile.activity")
                .role(Role::Group)
                .aria_label("User profile")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(20.))
                .py(px(18.))
                .flex()
                .justify_center()
                .child(content.child(note(message, cx)));
        };
        let stats = &review.stats;
        let mut metrics = div()
            .id("ordinary.profile.metrics")
            .role(Role::Group)
            .aria_label("Profile metrics")
            .w_full()
            .flex()
            .flex_wrap()
            .border_1()
            .border_color(theme.border)
            .rounded_xl()
            .py(px(12.));
        for (index, (label, value)) in [
            ("Saved chats", stats.total.to_string()),
            ("Projects", review.project_count.to_string()),
            ("Chats this month", stats.this_month.to_string()),
            (
                "Longest streak",
                format!(
                    "{} {}",
                    stats.longest,
                    if stats.longest == 1 { "day" } else { "days" }
                ),
            ),
            (
                "Current streak",
                format!(
                    "{} {}",
                    stats.current,
                    if stats.current == 1 { "day" } else { "days" }
                ),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let mut metric = div()
                .flex_1()
                .min_w(px(105.))
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .px_1()
                .child(
                    div()
                        .text_size(px(20.))
                        .text_color(if index==4 && stats.current>0 {theme.primary} else {theme.foreground})
                        .font_weight(FontWeight::BOLD)
                        .child(value),
                )
                .child(note(label, cx));
            if index != 0 {
                metric = metric.border_l_1().border_color(theme.border);
            }
            metrics = metrics.child(metric);
        }
        content = content.child(metrics);
        let mut showcase = div().w_full().flex().flex_col().gap_3()
            .child(heading("ordinary.profile.projects.heading", "Top projects", cx));
        if review.ranked.is_empty() {
            showcase = showcase.child(note(
                "Create a project to see it here.",
                cx,
            ));
        } else {
            let mut cards = div().w_full().flex().flex_wrap().gap_3();
            for project in review.ranked.iter().take(6) {
                cards = cards.child(project_card(project, busy, cx));
            }
            showcase = showcase.child(cards);
        }

        let mut tabs = div()
            .id("ordinary.profile.period")
            .role(Role::Group)
            .aria_label("Activity view")
            .flex()
            .gap_1();
        for period in [Period::Daily, Period::Weekly, Period::Cumulative] {
            tabs = tabs.child(period_tab(period, pane.period == period, cx));
        }
        let selection = detail(pane.period, review, pane.selected);
        let mut activity = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(heading(
                        "ordinary.profile.activity.heading",
                        "Chat activity",
                        cx,
                    ))
                    .child(tabs),
            )
            .child(
                div()
                    .id("ordinary.profile.chart.scroll")
                    .w_full()
                    .overflow_x_scroll()
                    .child(activity_chart(review, pane, cx)),
            )
            .child(
                div()
                    .id("ordinary.profile.chart.detail")
                    .role(Role::Status)
                    .aria_value(selection.clone())
                    .a11y_synthetic_children(|tree| {
                        tree.parent_node().set_live(gpui_kit::accesskit::Live::Polite);
                    })
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child(selection),
            );
        if pane.period == Period::Daily {
            let mut legend = div()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(11.))
                .text_color(theme.muted_foreground)
                .child("Less");
            for level in [0., 0.35, 0.55, 0.75, 1.] {
                legend = legend.child(div().size(px(10.)).rounded_sm().bg(if level == 0. {
                    theme.muted
                } else {
                    theme.primary.opacity(level)
                }));
            }
            activity = activity.child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .child(legend.child("More")),
            );
        }
        content = content.child(activity).child(showcase);
        let mut insights = div().w_full().flex().flex_col().gap_2().child(heading(
            "ordinary.profile.insights.heading",
            "Highlights",
            cx,
        ));
        let most_active = review
            .ranked
            .first()
            .filter(|p| p.chats > 0)
            .map(|p| p.name.replacen(" · tutorial", "", 1))
            .unwrap_or_else(|| "No activity yet".into());
        for (label, value) in [
            ("Most active project", most_active),
            ("Days with new chats", stats.active_days.to_string()),
            ("Pinned chats", review.pinned.to_string()),
            ("Archived chats", review.archived.to_string()),
        ] {
            insights = insights.child(
                div()
                    .w_full().border_b_1().border_color(theme.border)
                    .flex()
                    .justify_between()
                    .gap_3()
                    .py(px(7.))
                    .child(note(label, cx))
                    .child(div().text_size(px(13.)).child(value)),
            );
        }
        content = content.child(insights);
        div()
            .id("ordinary.profile.activity")
            .role(Role::Group)
            .aria_label("User profile")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(18.))
            .flex()
            .justify_center()
            .child(content)
    }
}
