use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Selectable;

pub(super) struct Category {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
    pub(super) group: &'static str,
    pub(super) keywords: &'static str,
}

impl Category {
    pub(super) fn display_label(&self) -> &'static str {
        self.label
    }
}

pub(super) fn category_icon(id: &str) -> ShellIcon {
    match id {
        "general" => ShellIcon::SlidersHorizontal,
        "notifications" => ShellIcon::Bell,
        "voice" => ShellIcon::Mic,
        "shortcuts" => ShellIcon::Keyboard,
        "skills" => ShellIcon::Sparkles,
        "connectors" => ShellIcon::Plug,
        "plugins" => ShellIcon::Puzzle,
        "mcp" => ShellIcon::Server,
        "hooks" => ShellIcon::Webhook,
        "connections" => ShellIcon::Globe,
        "code" => ShellIcon::CodeXml,
        "memory" => ShellIcon::Brain,
        "connection" => ShellIcon::Cable,
        "mobile" => ShellIcon::Smartphone,
        "control" => ShellIcon::MousePointer2,
        "desktop" => ShellIcon::Monitor,
        "account" => ShellIcon::UserRound,
        "billing" => ShellIcon::CreditCard,
        "updates" => ShellIcon::RefreshCw,
        _ => ShellIcon::Info,
    }
}
pub(super) const CATEGORIES: &[Category] = &[
    Category { id: "general", label: "General", group: "Preferences", keywords: "appearance theme light dark system response font transcript text size width reduce motion animations composer enter to send autocomplete prediction suggestions tab files document viewer preview generated" },
    Category { id: "notifications", label: "Notifications", group: "Preferences", keywords: "task completion completions alerts needs attention approval notification sound background" },
    Category { id: "voice", label: "Voice", group: "Preferences", keywords: "dictation microphone speech recognition language transcribe audio processing availability" },
    Category { id: "shortcuts", label: "Keyboard shortcuts", group: "Preferences", keywords: "keys keyboard commands hotkeys" },
    Category { id: "skills", label: "Skills", group: "Customize", keywords: "customize workflows commands catalog installed tools instructions" },
    Category { id: "connectors", label: "Connectors", group: "Customize", keywords: "customize apps integrations catalog installed tools" },
    Category { id: "plugins", label: "Plugins", group: "Customize", keywords: "customize bundles extensions catalog installed tools" },
    Category { id: "mcp", label: "MCP servers", group: "Customize", keywords: "customize model context protocol servers catalog installed tools" },
    Category { id: "hooks", label: "Hooks", group: "Customize", keywords: "customize project events commands automation" },
    Category { id: "connections", label: "Connections", group: "Customize", keywords: "connect Meta AI apps Gmail Google Drive calendar Outlook account plan upgrade Muse connected apps" },
    Category { id: "code", label: "Muse Code", group: "Coding", keywords: "reasoning effort model default approval approvals access permission permissions sandbox new chat" },
    Category { id: "memory", label: "Memory", group: "Coding", keywords: "your instructions memories personalization prompt projects" },
    Category { id: "connection", label: "Muse connection", group: "Coding", keywords: "cli binary executable runtime version status sandbox shell" },
    Category { id: "mobile", label: "Mobile devices", group: "Coding", keywords: "android tablet phone companion desktop pair devices connection" },
    Category { id: "control", label: "App control", group: "Coding", keywords: "native mcp codex inspect automation screenshots tools connection" },
    Category { id: "desktop", label: "Desktop Assist", group: "Coding", keywords: "windows apps native computer inspect screenshots automation permission allow revoke stop" },
    Category { id: "account", label: "Account", group: "Account & data", keywords: "login sign in meta ai muse bot connections whatsapp facebook" },
    Category { id: "billing", label: "Usage & billing", group: "Account & data", keywords: "allowance credits tokens payment subscription" },
    Category { id: "updates", label: "Updates", group: "Account & data", keywords: "version download install restart upgrade check app" },
    Category { id: "about", label: "About", group: "Account & data", keywords: "version desktop electron react documentation help" },
];

// Additional action labels for the native settings directory. The shared
// category names, groups and original keyword contract remain compatible.
fn native_actions(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "connection" => Some(("diagnostic diagnostics readiness startup check local muse cli restricted startup version probe managed settings echo host capabilities model catalog",
            "Open Muse connection for CLI startup diagnostics and host checks.")),
        "mcp" if cfg!(feature = "standalone") => Some(("oauth login sign-in sign-out sign in sign out review access auth authenticate configured server profile server permissions",
            "Review configured server access and eligible CLI sign-in or sign-out.")),
        "billing" => Some(("api key payer billing method sign-in sign in muse code account usage statement",
            "Review the saved payer, account sign-in and usage.")),
        "general" => Some(("current code folder history portable preferences export privacy local preferences storage report project text file backup recovery original replacement markdown conversation chat transcript download follow up suggestions suggestion source predictions local muse off",
            "Review local exports, storage and the follow-up suggestion source.")),
        "mobile" => Some(("pairing qr code revoke paired device companion reconnect",
            "Review connected devices and pairing controls.")),
        "control" => Some(("application control automation permissions window capture access revoke",
            "Review app-control access, navigation and capture permissions.")),
        "desktop" => Some(("desktop assist application permission inspect native app review revoke",
            "Review approved native application access.")),
        _ => None,
    }
}

pub(super) fn matching(query: &str) -> impl Iterator<Item = &'static Category> + '_ {
    match_categories(query, false)
}

fn matching_native(query: &str) -> impl Iterator<Item = &'static Category> + '_ {
    match_categories(query, true)
}

fn match_categories(query: &str, native: bool) -> impl Iterator<Item = &'static Category> + '_ {
    let words: Vec<String> = query
        .split(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect();
    CATEGORIES.iter().filter(move |category| {
        let label = category.label.to_lowercase();
        let keywords = category.keywords.to_lowercase();
        let group = if native { category.group.to_lowercase() } else { String::new() };
        let actions = if native { native_actions(category.id).map(|(terms, _)| terms).unwrap_or_default() } else { "" };
        words
            .iter()
            .all(|word| label.contains(word) || keywords.contains(word) || actions.contains(word)
                || group.contains(word) || native && category.id.contains(word))
    })
}

pub(super) struct Search {
    field: Entity<InputState>,
    cursor: Option<&'static str>,
    expanded: bool,
    scroll: ScrollHandle,
    anchors: std::collections::BTreeMap<&'static str, ScrollAnchor>,
    connections: Entity<InputState>,
    provider: &'static str,
    _connections_change: Subscription,
    _change: Subscription,
    _keyboard: Subscription,
}
impl Search {
    pub(super) fn reveal_category(&self, id: &str, w: &mut Window, cx: &mut App) {
        if let Some(anchor) = self.anchors.get(id) { anchor.scroll_to(w, cx); }
    }
    pub(super) fn collapse(&mut self) {
        self.cursor = None;
        self.expanded = false;
    }
    pub(super) fn focus(&self, w: &mut Window, cx: &mut App) {
        self.field.read(cx).focus_handle(cx).focus(w, cx);
    }
    pub(super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let field = cx.new(|cx| InputState::new(w, cx).placeholder("Search settings")
            .validate(|text, _| text.encode_utf16().count() <= 500));
        let change = cx.subscribe_in(&field, w, |view, field, event, w, cx| match event {
            InputEvent::Change => {
                if let Some(search) = &mut view.settings_routes.search {
                    search.cursor = None;
                    search.expanded = !field.read(cx).value().trim().is_empty();
                    search.scroll.set_offset(point(px(0.), px(0.)));
                }
                cx.notify();
            }
            InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } if view.section == Section::Appearance && !view.busy()
                && !matches!(view.actual_settings_page(), Page::Customize(_))
                && field.read(cx).focus_handle(cx).is_focused(w) => {
                if !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
                    || field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
                    || view.settings_routes.search.as_ref().is_none_or(|search| search.field.entity_id() != field.entity_id()) { return; }
                let query = field.read(cx).value();
                let cursor = view.settings_routes.search.as_ref().and_then(|s| s.cursor);
                if cursor.is_none() && query.trim().is_empty() {
                    return;
                }
                let chosen = matching_native(query.as_ref())
                    .filter(|row| view.supported_category(row.id))
                    .find(|row| cursor.is_none_or(|id| row.id == id));
                if let Some(row) = chosen {
                    view.open_settings_match(row.id, w, cx);
                }
            }
            _ => {}
        });
        let target = cx.weak_entity();
        let focus = field.read(cx).focus_handle(cx);
        let window_id = w.window_handle().window_id();
        let keyboard = cx.intercept_keystrokes(move |event, w, cx| {
            let key = &event.keystroke;
            let m = &key.modifiers;
            if event.input_preference != InputPreference::KeyBindings
                || w.window_handle().window_id() != window_id || !focus.is_focused(w)
                || m.control || m.platform || m.shift || m.alt
                || !matches!(key.key.as_str(), "up" | "down" | "home" | "end")
                || shortcuts::native_composition()
            {
                return;
            }
            let _ = target.update(cx, |view, cx| {
                if view.settings_routes.search.as_ref().is_none_or(|search|
                    search.field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some())) { return; }
                if view.move_settings_match(None, key.key.as_str(), w, cx) {
                    w.prevent_default();
                    cx.stop_propagation();
                }
            });
        });
        let scroll = ScrollHandle::new();
        let anchors = CATEGORIES.iter().map(|row| (row.id, ScrollAnchor::for_handle(scroll.clone()))).collect();
        let connections = cx.new(|cx| InputState::new(w, cx).placeholder("Search apps")
            .validate(|text, _| text.encode_utf16().count() <= 120));
        let connections_change = cx.subscribe(&connections, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        Self {
            connections,
            provider: "All",
            _connections_change: connections_change,
            field,
            cursor: None,
            expanded: false,
            scroll,
            anchors,
            _change: change,
            _keyboard: keyboard,
        }
    }
}

// Home/End stay with the input until a result has been selected.
fn settings_result_index(current: Option<usize>, len: usize, key: &str) -> Option<usize> {
    if len == 0 { return None; }
    let current = current.filter(|i| *i < len);
    match key {
        "down" => Some(current.map_or(0, |i| (i + 1) % len)),
        "up" => Some(current.map_or(len - 1, |i| (i + len - 1) % len)),
        "home" => current.map(|_| 0),
        "end" => current.map(|_| len - 1),
        _ => None,
    }
}

impl OrdinaryStartupView {
    fn move_settings_match(
        &mut self,
        from: Option<&'static str>,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.section != Section::Appearance || self.busy() || self.closing || self.opening
            || self.customize.pending || matches!(self.actual_settings_page(), Page::Customize(_))
        {
            return false;
        }
        let Some(search) = &self.settings_routes.search else { return false };
        let query = search.field.read(cx).value();
        let results: Vec<_> = matching_native(query.as_ref())
            .filter(|row| self.supported_category(row.id))
            .collect();
        let len = results.len();
        if len == 0 { return false; }
        let current = from.or(search.cursor)
            .and_then(|id| results.iter().position(|row| row.id == id));
        let Some(next) = settings_result_index(current, len, key) else { return false };
        let Some(search) = &mut self.settings_routes.search else { return false };
        search.cursor = Some(results[next].id);
        search.expanded = true;
        // Groups can wrap over several lines. Reveal the selected item itself,
        // not just the first row of its group.
        if let Some(anchor) = search.anchors.get(results[next].id) { anchor.scroll_to(w, cx); }
        search.focus(w, cx);
        cx.notify();
        true
    }
    fn open_settings_match(&mut self, id: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Appearance || self.closing || self.opening
            || self.customize.pending || matches!(self.actual_settings_page(), Page::Customize(_))
            || self.busy() && (id != "billing" || self.billing_activity_blocks_navigation(cx))
            || !self.supported_category(id) || !w.is_visible() || !w.is_window_active()
            || shortcuts::native_composition() { return; }
        if let Some(search) = &self.settings_routes.search {
            if search.field.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) { return; }
            let query = search.field.read(cx).value();
            if !matching_native(query.as_ref()).any(|row| row.id == id) { return; }
        }
        if self.selected_settings_category() == Some(id) {
            if let Some(search) = &mut self.settings_routes.search { search.collapse(); }
            self.keyboard.settings.focus(w, cx);
            cx.notify();
        } else {
            self.select_settings_category(id, w, cx);
        }
    }
    pub(in crate::ordinary_startup_view) fn connection_filters(&self, busy: bool, cx: &mut Context<Self>)
        -> (Div, String, &'static str)
    {
        let Some(search) = &self.settings_routes.search else { return (div(), String::new(), "All") };
        let query = search.connections.read(cx).value().trim().to_lowercase();
        let mut tabs = div().flex().items_center().rounded(px(15.)).p_1().bg(cx.theme().muted);
        for (i, provider) in ["All", "Google", "Microsoft", "Other"].into_iter().enumerate() {
            let active = search.provider == provider;
            tabs = tabs.child(Button::new(("connections.provider",i)).ghost().compact()
                .rounded(px(11.)).label(provider)
                .bg(if active { cx.theme().primary.opacity(0.15) } else { cx.theme().muted })
                .text_color(if active { cx.theme().primary } else { cx.theme().muted_foreground })
                .selected(active).toggled(active)
                .on_activate(busy, cx.listener(move |v,_,_,cx| {
                    if let Some(state) = &mut v.settings_routes.search {
                        state.provider = provider;
                        cx.notify();
                    }
                })));
        }
        let row = div().flex().flex_wrap().gap_3().items_center()
            .child(div().flex_1().min_w(px(170.)).child(Input::new(&search.connections)
                .prefix(Icon::new(ShellIcon::Search).size(px(15.)).text_color(cx.theme().muted_foreground))
                .cleanable(true).aria_label("Search apps").disabled(busy)))
            .child(tabs);
        (row, query, search.provider)
    }

    pub(in crate::ordinary_startup_view) fn prepare_settings_search(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_routes.search.is_none() {
            self.settings_routes.search = Some(Search::new(w, cx));
        }
    }
    /// The settings sidebar keeps search and category navigation together.
    /// Its scroll handle also drives keyboard selection in the search field.
    pub(super) fn settings_directory(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let active = self.selected_settings_category();
        let search = self.settings_routes.search.as_ref();
        let cursor = search.and_then(|s| s.cursor);
        let locked = self.customize.pending || self.settings_routes.payer.writing
            || self.settings_routes.private_input_visible()
            || matches!(self.actual_settings_page(), Page::Customize(_));
        let query = search.map(|s| s.field.read(cx).value().to_string()).unwrap_or_default();
        let mut sidebar = div().min_h_0().min_w_0().flex().flex_col().gap_3();
        if let Some(search) = search {
            let field = search.field.clone();
            let mut row = div().min_w_0().flex().items_center().gap_1()
                .child(div().flex_1().min_w_0().child(
                    Input::new(&field).aria_label("Search settings").disabled(locked || busy),
                ));
            if !query.is_empty() {
                row = row.child(Button::new("ordinary.settings.search.clear")
                    .ghost().icon(ShellIcon::X).accessibility_label("Clear settings search")
                    .on_activate(locked || busy, cx.listener(move |view, _, w, cx| {
                        if view.section != Section::Appearance
                            || view.settings_routes.search.as_ref().is_none_or(|s| s.field != field)
                            || view.busy() || view.closing || view.opening || !w.is_visible()
                            || !w.is_window_active() || shortcuts::native_composition()
                            || field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
                        { return; }
                        field.update(cx, |input, cx| input.set_value("", w, cx));
                        field.read(cx).focus_handle(cx).focus(w, cx);
                    })));
            }
            sidebar = sidebar.child(row);
        }
        if self.settings_routes.private_input_visible() {
            return sidebar.child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Finish the private entry to browse other sections."));
        }
        let mut categories = div().id("ordinary.settings.categories")
            .role(Role::Group).aria_label("Settings categories")
            .min_h_0().min_w_0().flex_1().overflow_y_scroll()
            .flex().flex_col().gap_4().pr_1();
        if let Some(search) = search {
            categories = categories.track_scroll(&search.scroll);
        }
        if query.trim().is_empty() {
            let overview = self.actual_settings_page() == Page::Overview;
            categories = categories.child(Button::new("ordinary.settings.overview")
                .accessibility_id("ordinary.settings.overview")
                .ghost().w_full().h(px(33.)).px_2().rounded(px(10.))
                .accessibility_label("Overview").selected(overview).toggled(overview)
                .child(workspace_rail::row(ShellIcon::LayoutDashboard, "Overview"))
                .on_activate(locked || busy, cx.listener(|view, _, w, cx| {
                    view.settings_overview(w, cx);
                })));
        }
        let results: Vec<_> = matching_native(&query).filter(|row| self.supported_category(row.id)).collect();
        if !query.trim().is_empty() {
            let msg = match (results.len(), cursor) {
                (0, _) => "No settings found. Try theme, microphone or export.".to_owned(),
                (_, Some(id)) => CATEGORIES.iter().find(|row| row.id == id)
                    .map_or_else(|| "Use ↑ and ↓ to choose a section".to_owned(),
                        |row| format!("{} · Enter opens this section", row.display_label())),
                (1, _) => "1 matching section".to_owned(),
                (n, _) => format!("{n} matching sections"),
            };
            categories = categories.child(div().id("ordinary.settings.search.status")
                .role(Role::Status).aria_label(msg.clone()).text_xs()
                .text_color(cx.theme().muted_foreground).child(msg));
        }
        for group in results.chunk_by(|a, b| a.group == b.group) {
            let mut section = div().id(SharedString::from(format!("ordinary.settings.group.{}", group[0].id)))
                .role(Role::Group).aria_label(group[0].group)
                .flex().flex_col().gap_1()
                .child(div().px_2().pb_1().text_xs().font_weight(FontWeight::MEDIUM)
                    .text_color(cx.theme().muted_foreground).child(group[0].group));
            for category in group {
                let id = category.id;
                let button_id = SharedString::from(format!("ordinary.settings.category.{id}"));
                let button = Button::new(button_id.clone()).accessibility_id(button_id)
                    .ghost().w_full().h(px(33.)).px_2().rounded(px(10.))
                    .accessibility_label(category.display_label()).selected(cursor.or(active) == Some(id))
                    .toggled(active == Some(id))
                    .child(div().flex().items_center().w_full().gap_2()
                        .child(Icon::new(category_icon(id)).size(px(16.)).text_color(
                            if active == Some(id) { cx.theme().primary } else { cx.theme().muted_foreground }))
                        .child(div().flex_1().min_w_0().truncate().child(category.display_label()))
                        .when(active == Some(id), |r| r.child(div().size(px(6.)).rounded_full().bg(cx.theme().primary))))
                    .on_activate(
                        locked || (busy && (id != "billing" || self.billing_activity_blocks_navigation(cx))),
                        cx.listener(move |view, _, w, cx| { view.open_settings_match(id, w, cx); }),
                    );
                let anchor = search.and_then(|s| s.anchors.get(id)).cloned();
                let mut item = div().id(SharedString::from(format!("ordinary.settings.nav.{id}")))
                    .anchor_scroll(anchor).min_w_0().flex().flex_col().gap_1()
                    .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, w, cx| {
                        let key = &event.keystroke;
                        let m = &key.modifiers;
                        if !m.control && !m.alt && !m.platform && !m.shift
                            && !event.prefer_character_input
                            && matches!(key.key.as_str(), "up" | "down" | "home" | "end")
                            && !shortcuts::native_composition()
                            && view.move_settings_match(Some(id), key.key.as_str(), w, cx)
                        {
                            w.prevent_default();
                            cx.stop_propagation();
                        }
                    })).child(button);
                if !query.trim().is_empty() && !matching(&query).any(|original| original.id == id) {
                    if let Some((_, hint)) = native_actions(id) {
                        item = item.child(div().px_2().text_xs().text_color(cx.theme().muted_foreground).child(hint));
                    }
                }
                section = section.child(item);
            }
            categories = categories.child(section);
        }
        sidebar.child(categories)
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn native_search_finds_visible_group_and_category_id() {
    let preferences: Vec<_> = matching_native("preferences").map(|c| c.id).collect();
    assert!(preferences.contains(&"general"));
    assert!(preferences.contains(&"voice"));
    assert!(!preferences.contains(&"billing"));
    assert!(matching_native("coding cli").any(|c| c.id == "connection"));
    assert!(matching_native("mcp").any(|c| c.id == "mcp"));
    // Shared category matching retains its existing behavior.
    assert!(!matching("preferences").any(|c| c.id == "general"));
}

#[cfg(test)]
mod result_focus_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn general_replaces_the_data_page_and_keeps_actions_searchable() {
        assert!(!CATEGORIES.iter().any(|row| row.id == "data"));
        for query in ["follow up suggestions", "suggestion source", "markdown conversation", "preference export"] {
            assert!(matching_native(query).any(|row| row.id == "general"), "{query}");
        }
        assert!(!matching_native("provider session backup").any(|row| row.id == "general"));
    }
    #[::core::prelude::v1::test]
    fn empty_and_stale_results_do_not_capture_caret_keys() {
        assert_eq!(settings_result_index(None, 0, "down"), None);
        assert_eq!(settings_result_index(None, 3, "home"), None);
        assert_eq!(settings_result_index(Some(9), 3, "end"), None);
        assert_eq!(settings_result_index(None, 3, "down"), Some(0));
        assert_eq!(settings_result_index(Some(0), 3, "up"), Some(2));
        assert_eq!(settings_result_index(Some(1), 3, "end"), Some(2));
    }
}
