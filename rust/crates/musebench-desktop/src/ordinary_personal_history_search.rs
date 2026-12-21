// A title filter over the verified, already-loaded rows. The query belongs
// solely to this input. It never becomes a browser action or a saved pin.
use gpui_kit::component::input::{Input, InputEvent, InputState};

struct TitleSearch {
    input: Entity<InputState>,
    _change: Subscription,
    limits: [usize; 2],
    revision: Rc<()>,
    // None keeps the existing combined-title search unchanged.
    pin_cursor: Option<usize>,
}

impl TitleSearch {
    fn query(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_lowercase()
    }
}

fn title_matches(row: &Chat, needle: &str) -> bool {
    needle.is_empty() || row.title.to_lowercase().contains(needle)
}

fn pin_title_matches(title: &str, needle: &str) -> bool {
    let title = title.to_lowercase();
    needle.split_whitespace().all(|word| title.contains(word))
}

fn pin_cursor_step(key: &str, current: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let current = current.min(last);
    match key {
        "up" => Some(if current == 0 { last } else { current - 1 }),
        "down" => Some(if current == last { 0 } else { current + 1 }),
        "pageup" => Some(current.saturating_sub(HISTORY_PAGE)),
        "pagedown" => Some((current + HISTORY_PAGE).min(last)),
        _ => None,
    }
}

impl Pane {
    pub(in crate::ordinary_startup_view) fn history_search_open(&self) -> bool {
        self.meta.groups.search.is_some()
    }
}

impl Meta {
    fn history_group_visible(&self, group: HistoryGroup) -> bool {
        if self.history_source != HistorySource::Recents && group == HistoryGroup::Recents {
            return false;
        }
        if self.groups.search.as_ref().is_some_and(|s| s.pin_cursor.is_some()) {
            return group == HistoryGroup::Pins;
        }
        self.groups.search.is_some() || self.groups.open[group as usize]
    }
}

impl HistoryGroups {
    fn page_limit(&self, idx: usize) -> usize {
        self.search
            .as_ref()
            .map_or(self.limits[idx], |search| search.limits[idx])
            .max(HISTORY_PAGE)
    }

    fn current_search(&self, expected: &Option<Rc<()>>) -> bool {
        match (&self.search, expected) {
            (None, None) => true,
            (Some(search), Some(token)) => Rc::ptr_eq(&search.revision, token),
            _ => false,
        }
    }
}

impl OrdinaryStartupView {
    fn begin_history_search(&mut self, pins: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || !w.is_visible()
            || !w.is_window_active()
            || native_composition()
            || !self
                .reviewed_history()
                .is_some_and(|state| state.groups.search.is_none() && state.timeline_ready())
        {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(if pins { "Find a pinned chat" } else { "Find a chat by title" })
                .validate(|s, _| {
                    s.encode_utf16().take(201).count() <= 200 && !s.chars().any(char::is_control)
                })
        });
        let change = cx.subscribe(&input, |view, input, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            if let Some(search) = view
                .personal_browser
                .meta
                .groups
                .search
                .as_mut()
                .filter(|s| s.input.entity_id() == input.entity_id())
            {
                // An old row or page button must be inert even if it occupied
                // the same list position as a match in the new search.
                search.revision = Rc::new(());
                search.limits = [HISTORY_PAGE; 2];
                search.pin_cursor = search.pin_cursor.map(|_| 0);
                cx.notify();
            }
        });
        self.app_control.suspend_document_frame();
        let groups = &mut self.personal_browser.meta.groups;
        groups.search_return.get_or_insert_with(|| cx.focus_handle());
        groups.search = Some(TitleSearch {
            input: input.clone(),
            _change: change,
            limits: [HISTORY_PAGE; 2],
            revision: Rc::new(()),
            pin_cursor: pins.then_some(0),
        });
        input.update(cx, |field, cx| field.focus(w, cx));
        cx.notify();
    }

    fn finish_history_search(
        &mut self,
        input: &Entity<InputState>,
        close: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.reviewed_history().is_some_and(|state| {
            state
                .groups
                .search
                .as_ref()
                .is_some_and(|s| s.input.entity_id() == input.entity_id())
        }) || native_composition()
            || input.update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
        {
            return false;
        }
        if close {
            self.personal_browser.meta.groups.search = None;
            if let Some(panel) = &self.personal_browser.meta.groups.search_return {
                panel.focus(w, cx);
            }
        } else {
            input.update(cx, |field, cx| {
                field.set_value("", w, cx);
                field.focus(w, cx);
            });
        }
        cx.notify();
        true
    }

    fn history_search_controls(&self, state: &Meta, cx: &mut Context<Self>) -> Div {
        let row = div().flex().flex_wrap().items_center().gap_2();
        let Some(search) = &state.groups.search else {
            return row.child(
                Button::new("personal.meta.history.search")
                    .label("Find in loaded chats")
                    .on_activate(
                        !state.timeline_ready() || state.chats.is_empty(),
                        cx.listener(|view, _, w, cx| view.begin_history_search(false, w, cx)),
                    ),
            ).child(
                Button::new("personal.meta.pins.search")
                    .label("Find pinned chats")
                    .on_activate(
                        !state.timeline_ready() || !state.chats.iter().any(|row| HistoryGroup::Pins.includes(row)),
                        cx.listener(|view, _, w, cx| view.begin_history_search(true, w, cx)),
                    ),
            );
        };
        let input = &search.input;
        let query = search.query(cx);
        let pins = search.pin_cursor.is_some();
        let mut preview = None;
        let status = if let Some(cursor) = search.pin_cursor {
            let matches: Vec<_> = state.chats.iter().filter(|row| {
                HistoryGroup::Pins.includes(row) && pin_title_matches(&row.title, &query)
            }).collect();
            let total = matches.len();
            let index = cursor.min(total.saturating_sub(1));
            if let Some(&row) = matches.get(index) {
                preview = Some((row.clone(), index, total));
                let hint = if row.recent || row.path.is_some() { "Enter opens" } else { "Refresh Recents to open" };
                format!("Pin {} of {total} · {} · ↑ ↓ or Page Up/Down · {hint}", index + 1, row.title)
            } else {
                "No pinned chats match this search.".into()
            }
        } else {
            // Count unique chats once even when a pinned row is also recent.
            let count = state.chats.iter().filter(|row| title_matches(row, &query)).count();
            format!("{count} of {} loaded titles", state.chats.len())
        };
        let revision = Some(search.revision.clone());
        let escape = input.clone();
        let clear = input.clone();
        let close = input.clone();
        row.child(
            div()
                .id("personal.meta.history.search-field")
                .w(px(220.))
                .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, w, cx| {
                    let key = &event.keystroke;
                    let m = &key.modifiers;
                    if event.is_held || m.control || m.shift || m.alt || m.platform {
                        return;
                    }
                    let handled = if key.key == "escape" {
                        let empty = escape.read(cx).value().is_empty();
                        view.finish_history_search(&escape, empty, w, cx)
                    } else if pins && matches!(key.key.as_str(), "up" | "down" | "pageup" | "pagedown" | "enter") {
                        if native_composition() || !w.is_visible() || !w.is_window_active()
                            || !escape.read(cx).focus_handle(cx).is_focused(w)
                            || escape.update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
                        {
                            return;
                        }
                        if let Some((row, index, total)) = &preview {
                            if !view.busy() && view.reviewed_history().is_some_and(|state| {
                                state.timeline_ready() && state.groups.current_search(&revision)
                                    && state.groups.search.as_ref().is_some_and(|s| {
                                        s.input.entity_id() == escape.entity_id()
                                            && s.query(cx) == query
                                            && s.pin_cursor.map(|i| i.min(total - 1)) == Some(*index)
                                    })
                                    && state.chats.iter().filter(|r| HistoryGroup::Pins.includes(r)
                                        && pin_title_matches(&r.title, &query)).nth(*index) == Some(row)
                            }) {
                                if let Some(next) = pin_cursor_step(&key.key, *index, *total) {
                                    if let Some(search) = &mut view.personal_browser.meta.groups.search {
                                        search.pin_cursor = Some(next);
                                        search.revision = Rc::new(());
                                        cx.notify();
                                    }
                                } else if key.key == "enter" && (row.recent || row.path.is_some()) {
                                    view.personal_browser.meta.groups.selected = HistoryGroup::Pins;
                                    view.request_meta(Action::Open(row.clone()), w, cx);
                                }
                            }
                        }
                        true
                    } else {
                        false
                    };
                    if handled {
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                }))
                .child(Input::new(input).aria_label(if pins {
                    "Find pinned Meta chats. Use arrow keys or Page Up and Page Down, then Enter."
                } else {
                    "Filter loaded Meta chat titles locally"
                })),
        )
        .child(
            div()
                .id("personal.meta.history.search-status")
                .role(Role::Status)
                .aria_label(status.clone())
                .child(status),
        )
        .child(
            Button::new("personal.meta.history.search-clear")
                .label("Clear")
                .on_activate(
                    input.read(cx).value().is_empty(),
                    cx.listener(move |view, _, w, cx| {
                        view.finish_history_search(&clear, false, w, cx);
                    }),
                ),
        )
        .child(
            Button::new("personal.meta.history.search-close")
                .label("Close search")
                .on_activate(
                    false,
                    cx.listener(move |view, _, w, cx| {
                        view.finish_history_search(&close, true, w, cx);
                    }),
                ),
        )
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_pin_search_supports_multiple_terms_and_large_lists() {
    assert!(pin_title_matches("Café Ω planning", "planning café"));
    assert!(!pin_title_matches("Café Ω planning", "planning trip"));
    assert_eq!(pin_cursor_step("down", 0, 0), None);
    assert_eq!(pin_cursor_step("up", 0, 157), Some(156));
    assert_eq!(pin_cursor_step("down", 156, 157), Some(0));
    assert_eq!(pin_cursor_step("pagedown", 100, 157), Some(100 + HISTORY_PAGE));
    assert_eq!(pin_cursor_step("pageup", 1, 157), Some(0));
    assert_eq!(pin_cursor_step("pagedown", 155, 157), Some(156));
    assert_eq!(pin_cursor_step("enter", 0, 1), None);
}
