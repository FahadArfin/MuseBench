// Group state is confined to the current verified reader. Provider pins and
// local pins share a list, but pin actions only change MuseBench's own copy.
use gpui_kit::component::Selectable as _;
include!("ordinary_personal_history_search.rs");

const HISTORY_PAGE: usize = 6;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum HistoryGroup {
    Pins,
    #[default]
    Recents,
}

impl HistoryGroup {
    fn includes(self, row: &Chat) -> bool {
        match self {
            Self::Pins => row.provider_pin || row.local_pin,
            Self::Recents => row.recent,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Pins => "Pinned chats",
            Self::Recents => "Recents",
        }
    }
}

#[derive(Default)]
struct HistoryGroups {
    open: [bool; 2],
    limits: [usize; 2],
    selected: HistoryGroup,
    requested: Option<HistoryGroup>,
    search: Option<TitleSearch>,
    search_return: Option<FocusHandle>,
}

impl HistoryGroups {
    fn loaded(&mut self, changed: bool, previous: HistorySource, source: HistorySource) {
        let requested = self.requested.take();
        if changed {
            *self = Self::default();
        } else if previous != source {
            self.search = None;
        }
        if source != HistorySource::Recents {
            self.open = [true, false];
            self.selected = HistoryGroup::Pins;
        } else if let Some(group) = requested {
            self.open[group as usize] = true;
        } else if previous != HistorySource::Recents || self.open == [false, false] {
            self.open[HistoryGroup::Recents as usize] = true;
        }
    }
}

impl OrdinaryStartupView {
    fn reviewed_history(&self) -> Option<&Meta> {
        let pane = &self.personal_browser;
        if self.section != Section::Personal
            || pane.selected != Some(Kind::MetaHistory)
            || !pane.visible
            || pane.closing
            || pane.unknown
            || pane.preparing
            || pane.creating.is_some()
            || pane.profile_private()
            || pane.tab(Kind::Account).is_some()
            || pane.signals.borrow().popup.is_some()
            || pane.signals.borrow().invalidate.is_some()
            || !pane.same_personal_profile(&self.saved.profile)
        {
            return None;
        }
        let tab = pane.tab(Kind::MetaHistory)?;
        let s = tab.state.borrow();
        if !s.visible
            || !s.committed_site
            || s.loading
            || s.auth
            || s.expired
            || s.closed
            || s.failed
            || s.process_failed
            || s.account_boundary
            || pane.meta.profile_owner(tab).is_none()
        {
            return None;
        }
        Some(&pane.meta)
    }

    fn history_toggle(
        &self,
        group: HistoryGroup,
        disabled: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let (id, title) = match group {
            HistoryGroup::Pins => ("personal.meta.pinned", "Pinned Meta chats"),
            HistoryGroup::Recents => ("personal.meta.recents", "Recent Meta chats"),
        };
        let current = self
            .reviewed_history()
            .filter(|state| !disabled && state.history_source == HistorySource::Recents);
        let idx = group as usize;
        let expanded =
            current.is_some_and(|state| state.history_group_visible(group));
        let verb = if expanded { "Collapse" } else { "Expand" };
        let label = match current {
            Some(state) => format!(
                "{title} ({})",
                state.chats.iter().filter(|c| group.includes(c)).count()
            ),
            None => title.to_owned(),
        };
        Button::new(id)
            .label(label)
            .accessibility_label(format!("{verb} Meta {}", group.name()))
            .selected(expanded)
            .toggled(expanded)
            .on_activate(
                locked || self.personal_browser.history_search_open(),
                cx.listener(move |view, _, w, cx| {
                    if view.busy()
                        || !w.is_visible()
                        || !w.is_window_active()
                        || native_composition()
                        || view.personal_browser.profile_private()
                        || view.personal_browser.history_search_open()
                        || !view.personal_browser.meta.timeline_ready()
                    {
                        return;
                    }
                    let open = view.reviewed_history().is_some_and(|state| {
                        state.history_source == HistorySource::Recents && state.groups.open[idx]
                    });
                    if open != expanded {
                        return;
                    }
                    if expanded {
                        view.personal_browser.meta.groups.open[idx] = false;
                        cx.notify();
                        return;
                    }
                    // Every explicit expansion refreshes the signed-in reader.
                    // A local-only pin lookup stays on its separate, read-only path.
                    view.request_meta(Action::History, w, cx);
                    let state = &mut view.personal_browser.meta;
                    if matches!(state.queued, Some(Action::History)) {
                        state.groups.requested = Some(group);
                    }
                }),
            )
    }

    fn meta_history_panel(
        &self,
        panel: Stateful<Div>,
        mut bar: Div,
        disabled: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let state = &self.personal_browser.meta;
        bar = bar.child(self.meta_button(
            "personal.meta.refresh",
            "Refresh recent chats",
            Action::History,
            locked,
            cx,
        ));
        if let Some(group) = state.groups.requested {
            let status = match group {
                HistoryGroup::Pins => "Loading pinned chats…",
                HistoryGroup::Recents => "Loading recent chats…",
            };
            return panel.child(
                bar.child(
                    div()
                        .id("personal.meta.history.loading")
                        .role(Role::Status)
                        .aria_label(status)
                        .child(status),
                ),
            );
        }
        if !state.message.is_empty() {
            bar = bar.child(state.message.clone());
        }
        if disabled || self.reviewed_history().is_none() {
            return panel.child(bar);
        }
        let panel = match &state.groups.search_return {
            Some(focus) => panel.track_focus(focus),
            None => panel,
        };
        let mut panel = panel.child(bar.child(self.history_search_controls(state, cx)));
        if state.history_source != HistorySource::Recents {
            let notice = if state.history_source == HistorySource::RecentsUnavailable {
                "Recents is unavailable. Showing only MuseBench pins for the verified Meta account."
            } else {
                "Showing only MuseBench pins for the verified Meta account."
            };
            panel = panel.child(
                div()
                    .id("personal.meta.local.status")
                    .role(Role::Status)
                    .child(notice),
            );
        }
        let mut columns = div().id("personal.meta.rows").flex().gap_2().min_w_0();
        for group in [HistoryGroup::Pins, HistoryGroup::Recents] {
            if state.history_group_visible(group) {
                columns = columns.child(self.history_column(state, group, locked, cx));
            }
        }
        panel.child(columns)
    }

    fn history_column(
        &self,
        state: &Meta,
        group: HistoryGroup,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, chat_id, pin_id) = match group {
            HistoryGroup::Pins => (
                "personal.meta.history.pins",
                "personal.meta.pinned.chat",
                "personal.meta.pinned.pin",
            ),
            HistoryGroup::Recents => (
                "personal.meta.history.recent",
                "personal.meta.chat",
                "personal.meta.pin",
            ),
        };
        let idx = group as usize;
        let limit = state.groups.page_limit(idx);
        let needle = state
            .groups
            .search
            .as_ref()
            .map(|search| search.query(cx))
            .unwrap_or_default();
        let revision = state
            .groups
            .search
            .as_ref()
            .map(|search| search.revision.clone());
        let cursor = state.groups.search.as_ref().and_then(|s| s.pin_cursor);
        let members = state.chats.iter().enumerate().filter(|(_, row)| {
            group.includes(row) && if cursor.is_some() {
                pin_title_matches(&row.title, &needle)
            } else {
                title_matches(row, &needle)
            }
        });
        let count = members.clone().count();
        let cursor = cursor.map(|i| i.min(count.saturating_sub(1)));
        // Keep the keyboard target first, even outside the original six rows.
        let offset = cursor.unwrap_or_default();
        let mut list = div()
            .id(id)
            .role(Role::Group)
            .aria_label(group.name())
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(160.))
            .overflow_y_scroll()
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::BOLD)
                    .child(format!("{} ({count})", group.name())),
            );
        if count == 0 {
            list = list.child(if !needle.is_empty() {
                "No matching titles."
            } else if state.history_source != HistorySource::Recents {
                "No local pins for this Meta account."
            } else if group == HistoryGroup::Pins {
                "Pin a recent chat to keep it here for this Meta account."
            } else {
                "No recent chats to show yet."
            });
        }
        for (position, (index, row)) in members.cycle().skip(offset).take(count.min(limit)).enumerate() {
            let highlighted = cursor.is_some() && position == 0;
            let selected =
                state.selected.as_ref() == Some(&row.id) && state.groups.selected == group;
            let mut label = if highlighted {
                format!("› {}", row.title)
            } else {
                row.title.clone()
            };
            if row.provider_pin {
                label.push_str(" · Pinned on Meta");
            }
            if row.local_pin {
                label.push_str(" · Pinned locally");
            }
            if selected {
                label.push_str(" · Selected");
            }
            let missing = !row.recent && row.path.is_none();
            if missing {
                label.push_str(" · Refresh Recents to find this chat");
            }
            let expected = row.clone();
            let open_revision = revision.clone();
            let open = Button::new((chat_id, index))
                .label(label)
                .selected(if cursor.is_some() { highlighted } else { selected })
                .on_activate(
                    locked || missing,
                    cx.listener(move |v, _, w, cx| {
                        if v.busy()
                            || !v.reviewed_history().is_some_and(|state| {
                                state.timeline_ready()
                                    && state.history_group_visible(group)
                                    && state.groups.current_search(&open_revision)
                                    && state.groups.page_limit(idx) == limit
                                    && state.chats.get(index) == Some(&expected)
                            })
                        {
                            return;
                        }
                        v.personal_browser.meta.groups.selected = group;
                        v.request_meta(Action::Open(expected.clone()), w, cx);
                    }),
                );
            let verb = if row.local_pin {
                "Unpin locally"
            } else {
                "Pin locally"
            };
            let expected = row.clone();
            let pin_revision = revision.clone();
            let pin = Button::new((pin_id, index))
                .label(verb)
                .accessibility_label(format!("{verb} · {}", row.title))
                .toggled(row.local_pin)
                .on_activate(
                    locked,
                    cx.listener(move |v, _, w, cx| {
                        if v.busy()
                            || !v.reviewed_history().is_some_and(|state| {
                                state.timeline_ready()
                                    && state.history_group_visible(group)
                                    && state.groups.current_search(&pin_revision)
                                    && state.groups.page_limit(idx) == limit
                                    && state.chats.get(index) == Some(&expected)
                            })
                        {
                            return;
                        }
                        v.request_meta(Action::Pin(expected.clone(), !expected.local_pin), w, cx);
                    }),
                );
            list = list.child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().min_w_0().overflow_hidden().child(open))
                    .child(pin),
            );
        }
        let mut pages = div().flex().flex_wrap().flex_shrink_0().gap_1();
        for (more, label, next) in [
            (true, "Show more", limit + HISTORY_PAGE),
            (false, "Show fewer", HISTORY_PAGE),
        ] {
            if (more && count <= limit) || (!more && limit <= HISTORY_PAGE) {
                continue;
            }
            let page_revision = revision.clone();
            pages = pages.child(
                Button::new((
                    if more {
                        "personal.meta.history.more"
                    } else {
                        "personal.meta.history.fewer"
                    },
                    idx,
                ))
                .label(label)
                .accessibility_label(format!("{label} Meta {}", group.name()))
                .on_activate(
                    locked,
                    cx.listener(move |v, _, _, cx| {
                        if !v.reviewed_history().is_some_and(|state| {
                            state.timeline_ready()
                                && state.history_group_visible(group)
                                && state.groups.current_search(&page_revision)
                                && state.groups.page_limit(idx) == limit
                        }) {
                            return;
                        }
                        let groups = &mut v.personal_browser.meta.groups;
                        if let Some(search) = &mut groups.search {
                            search.limits[idx] = next;
                        } else {
                            groups.limits[idx] = next;
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        list.child(pages)
    }
}
