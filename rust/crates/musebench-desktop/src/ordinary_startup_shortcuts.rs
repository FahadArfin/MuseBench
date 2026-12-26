use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};

fn summary_shortcut(key: &Keystroke) -> bool {
    let m = &key.modifiers;
    m.control && !m.alt && !m.platform &&
        ((!m.shift && key.key == ".") || (m.shift && key.key.eq_ignore_ascii_case("s")))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn summary_shortcuts_leave_save_and_typing_alone() {
    for key in ["ctrl-.", "ctrl-shift-s"] {
        assert!(summary_shortcut(&Keystroke::parse(key).unwrap()));
    }
    for key in [".", "ctrl-s", "ctrl-alt-.", "ctrl-shift-.", "shift-s", "s"] {
        assert!(!summary_shortcut(&Keystroke::parse(key).unwrap()));
    }
}

fn chat_number(key: &Keystroke) -> Option<usize> {
    let m = &key.modifiers;
    if !m.control || m.shift || m.alt || m.platform { return None; }
    match key.key.as_bytes() {
        [n @ b'1'..=b'9'] => Some(usize::from(*n - b'1')),
        _ => None,
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn numbered_chat_shortcuts_are_exact() {
    for (text, index) in [("ctrl-1",Some(0)),("ctrl-9",Some(8)),("ctrl-0",None),
        ("ctrl-shift-2",None),("alt-1",None),("2",None)] {
        assert_eq!(chat_number(&Keystroke::parse(text).unwrap()), index);
    }
}

pub(super) struct WorkspaceKeyboard {
    pub(super) sidebar: FocusHandle,
    pub(super) sidebar_scroll: ScrollHandle,
    pub(super) chat_rows: Vec<ChatFocus>,
    pub(super) chat_starts: std::collections::HashMap<musebench_platform::ordinary_profile::SidebarSection, usize>,
    pub(super) tools_scroll: ScrollHandle,
    pub(super) tools: FocusHandle,
    pub(super) find: FocusHandle,
    pub(super) rename_anchor: ScrollAnchor,
    pub(super) history: FocusHandle,
    pub(super) review_files: FocusHandle,
    pub(super) review_tools: FocusHandle,
    pub(super) settings: FocusHandle,
    pub(super) shortcut_query: Entity<InputState>,
    shortcut_group: Option<&'static str>,
    _shortcut_query_subscription: Subscription,
    pub(super) section_navigation: FocusHandle,
    pub(super) section_content: FocusHandle,
    pub(super) browser_handoff: Option<browser_handoff::Handoff>,
    focus_section: Option<Section>,
    remembered: [Option<WeakFocusHandle>; 7],
    return_to: Option<Section>,
    _subscription: Subscription,
}

pub(super) struct ChatFocus {
    pub(super) project: String,
    pub(super) id: String,
    pub(super) section: musebench_platform::ordinary_profile::SidebarSection,
    pub(super) focus: FocusHandle,
    pub(super) anchor: ScrollAnchor,
}

// This chord is reserved only while the ordinary Code workspace owns input.
fn recent_shortcut_key(key: &Keystroke) -> bool {
    key.key == "j" && key.modifiers.control && key.modifiers.shift
        && !key.modifiers.alt && !key.modifiers.platform
}

impl WorkspaceKeyboard {
    pub(super) fn settings_return(&self) -> Section {self.return_to.unwrap_or(Section::Code)}

    pub(super) fn sync_focus_section(&mut self, section: Section) {
        if self.focus_section != Some(section) {
            self.focus_section = Some(section);
            self.remembered = Default::default();
        }
    }
    pub(super) fn section_changed(&mut self, from: Section, to: Section) {
        self.sync_focus_section(to);
        if from != to {
            self.return_to = (to == Section::Appearance).then_some(from);
        }
    }
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let target = cx.weak_entity();
        let id = window.window_handle().window_id();
        let subscription = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != id
                || event.input_preference != InputPreference::KeyBindings
            {
                return;
            }
            let key = &event.keystroke;
            if key.key == "escape" && key.modifiers.alt && key.modifiers.control
                && !key.modifiers.platform && !key.modifiers.shift
            {
                let _ = target.update(cx, |view, cx| {
                    if view.stop_desktop_shortcut(cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                });
                return;
            }
            // The emergency stop is intentionally independent of focus. Other
            // workspace commands belong to the native host input surface only.
            if !foreground_workspace_focus(window) || native_composition() {
                return;
            }
            if key.key=="escape" && !key.modifiers.alt && !key.modifiers.control && !key.modifiers.shift && !key.modifiers.platform
                && target.update(cx,|view,cx|view.dismiss_live_voice(window,cx)).unwrap_or(false) {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if key.key=="v" && key.modifiers.alt && !key.modifiers.control && !key.modifiers.shift && !key.modifiers.platform {
                let _=target.update(cx,|view,cx|{
                    if view.live_voice_shortcut(window,cx){window.prevent_default();cx.stop_propagation();}
                });
                return;
            }
            let travel = key.modifiers.alt && !key.modifiers.control && !key.modifiers.shift
                && matches!(key.key.as_str(), "left" | "right" | "home");
            if (key.modifiers.alt && !travel) || key.modifiers.platform {
                return;
            }
            let normal = key.modifiers.control
                && !key.modifiers.shift
                && matches!(key.key.as_str(), "," | "b" | "k" | "n" | "f");
            let escape = key.key == "escape" && !key.modifiers.control && !key.modifiers.shift;
            #[cfg(feature = "standalone")]
            let normal = normal || key.modifiers.control && !key.modifiers.shift
                && matches!(key.key.as_str(), "p" | "r");
            #[cfg(feature = "standalone")]
            if !key.modifiers.control && !key.modifiers.shift
                && matches!(key.key.as_str(), "up" | "down" | "enter")
            {
                let _ = target.update(cx, |view, cx| {
                    if view.palette_input_key(key, window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                });
                return;
            }
            let focus_mode = key.modifiers.control && key.modifiers.shift && key.key == "f";
            let cycle_chat = (key.modifiers.control && key.key == "tab") || chat_number(key).is_some();
            let recent = recent_shortcut_key(key);
            let unread = key.modifiers.control && key.modifiers.shift && key.key == "u";
            if summary_shortcut(key) || normal || escape || travel || focus_mode || cycle_chat || recent || unread || matches!(key.key.as_str(),"f6"|"f7") {
                let _ = target.update(cx, |view, cx| {
                    if view.workspace_shortcut(key, window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                });
            }
        });
        let shortcut_query = cx.new(|cx| InputState::new(window, cx)
            .placeholder("Search shortcuts or keys")
            .validate(|text, _| text.encode_utf16().count() <= 256));
        let shortcut_query_subscription = cx.subscribe_in(&shortcut_query, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        let tools_scroll = ScrollHandle::new();
        Self {
            sidebar: cx.focus_handle(),
            sidebar_scroll: ScrollHandle::new(),
            chat_rows: Vec::new(),
            chat_starts: Default::default(),
            rename_anchor: ScrollAnchor::for_handle(tools_scroll.clone()),
            tools_scroll,
            tools: cx.focus_handle(),
            find: cx.focus_handle(),
            history: cx.focus_handle(),
            review_files: cx.focus_handle(),
            review_tools: cx.focus_handle(),
            settings: cx.focus_handle(),
            shortcut_query,
            shortcut_group: Some("Essentials"),
            _shortcut_query_subscription: shortcut_query_subscription,
            section_navigation: cx.focus_handle(),
            section_content: cx.focus_handle(),
            browser_handoff: None,
            focus_section: None,
            remembered: Default::default(),
            return_to: None,
            _subscription: subscription,
        }
    }
}

// Do not remove keyboard focus from an unfinished composition in any native
// input, including task-specific fields nested outside the composer.
pub(crate) fn native_composition() -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetFocus() -> isize;
    }
    #[link(name = "imm32")]
    unsafe extern "system" {
        fn ImmGetContext(hwnd: isize) -> isize;
        fn ImmGetCompositionStringW(context: isize, index: u32, buf: *mut u8, bytes: u32) -> i32;
        fn ImmReleaseContext(hwnd: isize, context: isize) -> i32;
    }
    unsafe {
        let hwnd = GetFocus();
        if hwnd == 0 {
            return false;
        }
        let context = ImmGetContext(hwnd);
        if context == 0 {
            return false;
        }
        let len = ImmGetCompositionStringW(context, 8, std::ptr::null_mut(), 0);
        ImmReleaseContext(hwnd, context);
        len > 0
    }
}

pub(super) fn foreground_workspace_focus(window: &Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetGUIThreadInfo, GUITHREADINFO, GUI_INMENUMODE,
        GUI_INMOVESIZE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE,
    };
    let Ok(RawWindowHandle::Win32(owner)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) else {
        return false;
    };
    let hwnd = owner.hwnd.get();
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let modal = GUI_INMENUMODE | GUI_INMOVESIZE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE;
    window.is_visible() && window.is_window_active()
        && unsafe { GetForegroundWindow().0 as isize == hwnd && GetGUIThreadInfo(0, &mut info).is_ok() }
        && info.hwndFocus.0 as isize == hwnd && info.hwndActive.0 as isize == hwnd
        && (info.flags & modal).0 == 0
}

impl OrdinaryStartupView {
    pub(super) fn native_section_focus_label(&self) -> Option<&'static str> {
        match self.section {
            Section::Home => Some("Code directory"),
            Section::Overview => Some("Project overview"),
            Section::RunOptions => Some("Run options"),
            Section::Work => Some("Work library and editor"),
            Section::Profile => Some("Profile activity"),
            Section::PromptShelf => Some("Prompt Shelf"),
            Section::Goal => Some("Goal"),
            Section::Guidance => Some("Project guidance"),
            Section::Appearance => Some("Settings content"),
            Section::Finance => Some("Finance content"),
            Section::Sites => Some("Sites content"),
            Section::Spaces => Some("Spaces content"),
            Section::Code | Section::Personal | Section::Imports => None,
        }
    }

    fn focus_workspace_area(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !foreground_workspace_focus(window) || native_composition() || self.has_full_view()
            || self.closing || self.opening || self.document_viewer.is_some() || self.feedback.is_some()
            || self.project_preview.active() || self.session_browser_open()
        { return false; }
        self.keyboard.sync_focus_section(self.section);
        let mut areas = Vec::with_capacity(5);
        if !self.chat_focus_active() && !self.appearance.collapsed() {
            areas.push((0, self.keyboard.sidebar.clone()));
        }
        if self.section == Section::Code {
            areas.push((1, self.keyboard.tools.clone()));
            if self.chat_find_open() {
                areas.push((2, self.keyboard.find.clone()));
            }
            areas.push((3, self.keyboard.history.clone()));
            if let Some(input) = self.composer.focus_input(cx) {
                areas.push((4, input));
            }
        } else {
            // Regions are only registered for the ordinary rendered native
            // section. Private previews, modal operations and provider pages
            // retain their existing keyboard ownership.
            if self.native_section_focus_label().is_none() || self.busy()
                || self.private_workspace_visible(cx) || self.navigation.reviewing_navigation()
                || self.finance.modal_active() || self.composer.composing(window, cx)
                || self.prompt_queue.composing(window, cx) || self.local_cli.composing(window, cx)
            { return false; }
            areas.push((5, self.keyboard.section_navigation.clone()));
            areas.push((6, self.keyboard.section_content.clone()));
        }
        let focused = window.focused(cx);
        let current = areas
            .iter()
            .position(|(_, area)| area.contains_focused(window, cx));
        if self.section != Section::Code && focused.is_some() && current.is_none() {
            // An independently focused popup or overlay is not a registered
            // region. Leave its keyboard focus with its owner.
            return false;
        }
        if let Some(index) = current {
            let region = areas[index].0;
            if let Some(remembered) = self.keyboard.remembered.get_mut(region).filter(|_| region != 4) {
                *remembered = focused.as_ref().map(FocusHandle::downgrade);
            }
        }
        let next = match current {
            Some(i) if reverse => (i + areas.len() - 1) % areas.len(),
            Some(i) => (i + 1) % areas.len(),
            None if reverse => areas.len() - 1,
            None => 0,
        };
        let (region, area) = &areas[next];
        let saved = self
            .keyboard
            .remembered
            .get(*region)
            .and_then(Option::as_ref)
            .and_then(WeakFocusHandle::upgrade)
            .filter(|handle| area.contains(handle, window));
        saved.as_ref().unwrap_or(area).focus(window, cx);
        true
    }

    pub(super) fn workspace_shortcut(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        #[cfg(feature = "standalone")]
        if self.palette.is_some() {
            if self.palette_composing(window, cx) {
                return false;
            }
            if matches!(key.key.as_str(), "escape" | "p") {
                self.dismiss_palette(window, cx);
            }
            return true;
        }
        if recent_shortcut_key(key) { return self.recent_shortcut(window,cx); }
        if key.key == "escape" && !key.modifiers.control && !key.modifiers.shift
            && !key.modifiers.alt && !key.modifiers.platform
            && self.close_recent_shortcut(window,cx,true) { return true; }
        if key.key == "f6" && (!foreground_workspace_focus(window) || native_composition()) {
            return false;
        }
        // Leave Escape to open overlays and input composition. Only the
        // current chat's own inline send may take it while the workspace is busy.
        if key.key == "escape" && !key.modifiers.control && !key.modifiers.shift
            && !key.modifiers.alt && !key.modifiers.platform && !self.closing && !self.opening
            && !self.has_full_view() && !self.chat_tools_expanded && !self.summary_visible()
            && !self.summary_diff_visible() && !self.workspace_tools_open() && !self.room_visible()
            && !self.private_workspace_visible(cx) && !self.session_browser_open()
            && !self.chat_library.is_open() && !self.chat_find_open() && !self.welcome_open
            && !self.navigation.reviewing_navigation() && !self.composer_review_open()
            && !self.composer.reviewing_close() && !self.composer.composing(window, cx)
            && !self.prompt_queue.composing(window, cx) && !native_composition()
            && self.stop_inline_send(cx)
        {
            return true;
        }
        // Layout changes remain available during a running turn.
        if key.modifiers.control && key.modifiers.shift && key.key == "f" {
            if !self.can_toggle_chat_focus() || self.has_full_view() || self.closing || self.opening
                || native_composition() || self.composer.composing(window, cx)
                || self.prompt_queue.composing(window, cx)
            {
                return false;
            }
            self.toggle_chat_focus(window, cx);
            return true;
        }
        // Keep the visible turn controls reachable during a Muse request.
        // F6 moves focus only; expanded layouts must still present the
        // ordinary conversation and no private review or navigation surface.
        if key.key == "f6" && (self.chat_focus_active()
            || (self.busy() && !self.workspace_read_pending() && self.can_toggle_chat_focus()
                && !self.chat_focus_navigation_open() && !self.private_workspace_visible(cx))) {
            if self.has_full_view() || self.closing || self.opening
                || native_composition() || self.composer.composing(window,cx)
                || self.prompt_queue.composing(window,cx)
            {
                return false;
            }
            return self.focus_workspace_area(key.modifiers.shift, window, cx);
        }
        // A chat that can safely park permits the same navigation by keyboard
        // as by sidebar click. Other shortcuts keep the full busy guard.
        let switch_chat = (key.key == "tab" && key.modifiers.control
            && !key.modifiers.alt && !key.modifiers.platform) || chat_number(key).is_some();
        if self.has_full_view()
            || self.closing
            || self.opening
            || (self.busy() && !switch_chat)
            || native_composition()
            || self.composer.composing(window, cx)
            || self.prompt_queue.composing(window, cx)
        {
            return false;
        }
        if key.modifiers.control && key.modifiers.shift && !key.modifiers.alt
            && !key.modifiers.platform && key.key == "u" {
            return self.open_next_unread_activity(window, cx);
        }
        match key.key.as_str() {
            #[cfg(feature = "standalone")]
            "p" => return self.open_palette(window, cx),
            #[cfg(feature = "standalone")]
            "r" if self.section == Section::Code && self.palette_available(cx) =>
                return self.show_prompt_recall(window, cx),
            "escape" if self.context_review_open() => {self.clear_context_review();cx.notify();},
            _ if self.context_review_open() => return true,
            "f7" if self.section==Section::Code && self.summary_diff_visible() && !self.summary_visible()
                && !self.chat_tools_expanded && !self.chat_find_open() && !self.private_workspace_visible(cx)
                && !self.chat_library.is_open() && !self.room_visible() && !self.session_browser_open()
                && !self.composer_review_open() && !self.composer.reviewing_close()
                && !key.modifiers.control && !key.modifiers.alt && !key.modifiers.platform =>
                return self.step_quick_review(key.modifiers.shift,window,cx),
            "escape" if self.section==Section::Code && (self.summary_diff_visible() || self.summary_visible())
                && !self.chat_tools_expanded && !self.chat_find_open() && !self.private_workspace_visible(cx)
                && !self.chat_library.is_open() && !self.room_visible() && !self.session_browser_open()
                && !self.composer_review_open() && !self.composer.reviewing_close()
                && !key.modifiers.control && !key.modifiers.shift && !key.modifiers.alt && !key.modifiers.platform => {
                if self.summary_visible() { self.toggle_summary(cx); }
                else { self.escape_quick_review(window, cx); }
                return true;
            }
            _ if summary_shortcut(key) => {
                if self.section!=Section::Code || self.chat_focus_active() || self.welcome_open
                    || self.private_workspace_visible(cx) || self.chat_find_open() || self.organizing()
                    || self.navigation.reviewing_navigation() || self.navigation.recent_open()
                    || self.chat_library.is_open() || self.room_visible() || self.session_browser_open()
                    || self.selected.as_ref().is_none_or(|s|s.task_id.is_none()) {return false;}
                self.toggle_summary(cx);
                return true;
            }
            _ if switch_chat => {
                if self.section != Section::Code || self.chat_selection_busy()
                    || self.chat_focus_active() || self.appearance.collapsed()
                    || self.private_workspace_visible(cx) || self.navigation.reviewing_navigation()
                    || self.chat_library.is_open() || self.chat_find_open() || self.organizing()
                    || self.composer.reviewing_close() || self.composer_review_open()
                {
                    return false;
                }
                let action = if let Some(index) = chat_number(key) {
                    if self.personal_product || self.voice_in_progress() || self.session_browser_open() {return false;}
                    self.numbered_chat(index)
                } else {
                    self.adjacent_visible_chat(key.modifiers.shift)
                };
                let Some(action) = action else {
                    return false;
                };
                // Use the same dirty-draft and ownership checks as a sidebar click.
                self.navigate_saved(action, window, cx);
                return true;
            }
            "escape" if self.workspace_tools_open() => self.close_workspace_tools(window, cx),
            "k" | "f6" if self.section == Section::Code && self.workspace_tools_open() => self.focus_workspace_tools(window, cx),
            "n" if self.workspace_tools_open() => return true,
            "left" | "right" if key.modifiers.alt => {
                return self.move_workspace_history(key.key == "right", window, cx);
            }
            "k" | "n" | "f6" if self.gallery.open() || self.session_browser_open() || self.organizing() || self.plan.open() => return false,
            "f6" => return self.focus_workspace_area(key.modifiers.shift, window, cx),
            "home" if key.modifiers.alt => {
                self.navigate_local_section(Section::Home, window, cx);
            }
            "," => {
                if self.section == Section::Appearance {
                    return true;
                }
                if self.navigate_local_section(Section::Appearance, window, cx) {
                    self.keyboard.settings.focus(window, cx);
                }
            }
            "b" if self.chat_focus_active() => self.toggle_chat_focus(window, cx),
            "b" if self.work.rich_text_focused(window, cx) => return false,
            "b" if self.section != Section::Appearance => {
                if self.appearance.review.is_none() {
                    return false;
                }
                let collapsed = self.appearance.collapsed();
                if !collapsed && self.keyboard.sidebar.contains_focused(window, cx) {
                    if self.section == Section::Code {
                        self.keyboard.history.focus(window, cx);
                    } else if self.native_section_focus_label().is_some()
                        && !self.private_workspace_visible(cx)
                        && !self.navigation.reviewing_navigation()
                    {
                        self.keyboard.section_navigation.focus(window, cx);
                    }
                }
                self.save_saved_appearance(
                    "sidebar",
                    if collapsed { "show" } else { "hide" },
                    window,
                    cx,
                );
            }
            "escape" if self.gallery.open() => self.close_gallery(window,cx),
            "f" if self.section == Section::Code && !self.gallery.open() && !self.plan.open()
                && !self.workspace_tools_open() && !self.session_browser_open() && !self.organizing()
                && self.document_viewer.is_none() && self.feedback.is_none() => {
                return self.show_chat_find(true, window, cx);
            }
            "escape" if self.section == Section::Code && self.chat_find_focused(window, cx) => {
                return self.show_chat_find(false, window, cx);
            }
            "k" if self.section == Section::Code => {
                self.chat_focus = false;
                if !self.chat_library.is_open() {
                    self.search_project_chats(window, cx);
                }
                self.chat_library.focus_search(window, cx);
            }
            "n" if self.section == Section::Code && self.selected.is_none()
                && self.saved.inputs.worker().is_none() => {
                if self.navigation.reviewing_navigation() || self.navigation.recent_open() || self.chat_find_open()
                    || !self.allow_native_navigation(window,cx) { return true; }
                self.chat_library.dismiss();
                self.chat_focus = false;
                self.welcome_open = true;
                self.navigation.request.read(cx).focus_handle(cx).focus(window,cx);
            }
            "n" if self.section == Section::Code && self.selected.is_some() => {
                if !self.allow_native_navigation(window, cx) {
                    return true;
                }
                self.chat_library.dismiss();
                self.chat_focus = false;
                self.navigation.show_new_chat(window, cx);
            }
            "escape" if self.section == Section::Appearance => {
                self.close_settings_route(window, cx);
            }
            "escape" if self.section == Section::Code => {
                if self.plan.open() {
                    if !self.leave_plan(window,cx) { return true; }
                } else if self.chat_library.is_open() && self.chat_library.focused(window, cx) {
                    self.chat_library.dismiss();
                } else if !self.navigation.close_focused_form(window, cx) {
                    return false;
                }
                self.keyboard.history.focus(window, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

// The native reference describes built-in, focus-dependent bindings. Search
// matches visible labels and chords; it does not infer conflicts or edit keys.
fn shortcut_matches(name: &str, key: &str, category: &str, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    let haystack = format!("{category} {name} {key}").to_lowercase();
    query.split_whitespace().all(|word| haystack.contains(word))
        || (!query.is_empty() && haystack.replace(' ', "").contains(&query.replace(' ', "")))
}

pub(super) fn shortcut_reference(enter: bool, keyboard: &WorkspaceKeyboard, cx: &mut Context<OrdinaryStartupView>) -> Stateful<Div> {
    let query=&keyboard.shortcut_query;
    let search = query.read(cx).value().to_string();
    let current = query.clone();
    let mut group = div()
        .id("ordinary.settings.shortcuts")
        .role(Role::Group)
        .aria_label("Keyboard shortcuts")
        .flex()
        .flex_col()
        .gap_1()
        .child(Input::new(query).aria_label("Search keyboard shortcuts"));
    if !search.is_empty() {
        group = group.child(Button::new("ordinary.settings.shortcuts.clear").label("Clear shortcut search")
            .on_activate(false, cx.listener(move |view, _, w, cx| {
                if view.keyboard.shortcut_query != current || native_composition()
                    || current.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) { return; }
                current.update(cx, |field, cx| { field.set_value("", w, cx); field.focus(w, cx); });
            })));
    }
    let mut section = "Essentials";
    let mut displayed = None;
    let mut count = 0;
    for (name, key) in [
        #[cfg(feature = "standalone")]
        ("Command palette", "Ctrl+P"),
        #[cfg(feature = "standalone")]
        ("Recall a prompt", "Ctrl+R"),
        ("Open settings", "Ctrl+,"),
        ("Open Code home", "Alt+Home"),
        ("Go back", "Alt+Left"),
        ("Go forward", "Alt+Right"),
        ("Search this chat", "Ctrl+F"),
        ("Next or previous match in chat search", "F3 or Shift+F3"),
        ("Find and organize chats", "Ctrl+K"),
        ("New chat", "Ctrl+N"),
        ("Toggle recent chats", "Ctrl+Shift+J"),
        ("Close recent chats", "Escape"),
        ("Stop a chat response", "Escape"),
        ("Toggle chat summary", "Ctrl+."),
        ("Jump to visible chat", "Ctrl+1 … Ctrl+9"),
        ("Next visible chat", "Ctrl+Tab"),
        ("Previous visible chat", "Ctrl+Shift+Tab"),
        ("Next unread chat", "Ctrl+Shift+U"),
        ("Edit last paused prompt at draft start", "Alt+Up"),
        ("Toggle chat focus mode", "Ctrl+Shift+F"),
        ("Toggle sidebar", "Ctrl+B"),
        ("Move focus among visible sidebar chats", "↑ ↓ Home End"),
        ("Rename focused chat", "F2"),
        ("Reorder a focused project or chat", "Alt+Shift+Up or Down"),
        ("Next workspace area", "F6 or Ctrl+F6"),
        ("Previous workspace area", "Shift+F6"),
        ("Return from the browser", "Ctrl+F6"),
        ("Close settings or chat search", "Escape"),
        (
            "Submit composer",
            if enter {
                "Enter or Ctrl+Enter"
            } else {
                "Ctrl+Enter"
            },
        ),
        (
            "Insert a new line",
            if enter {
                "Shift+Enter"
            } else {
                "Enter or Shift+Enter"
            },
        ),
        ("Add a draft caret above or below", "Ctrl+Alt+Up or Down"),
        #[cfg(feature = "standalone")]
        ("Select next matching draft occurrence", "Ctrl+D"),
        #[cfg(feature = "standalone")]
        ("Skip active draft occurrence", "Ctrl+Shift+D"),
        ("Clear secondary draft selections", "Escape"),
        ("Undo or redo draft edits", "Ctrl+Z or Ctrl+Y"),
        #[cfg(feature = "standalone")]
        ("Paste draft text or review large text and copied images", "Ctrl+V or context-menu Paste"),
        ("Browse composer commands", "/ or /help"),
        ("Choose a command", "↑ ↓ then Enter or Tab"),
        ("Browse command pages", "Page Up or Page Down"),
        ("Back or dismiss commands", "Escape"),
        ("Accept a local follow-up", "Tab"),
        ("Review or queue a saved Muse draft", "Alt+Enter"),
        ("Review a connected follow-up", if enter { "Enter or Ctrl+Enter" } else { "Ctrl+Enter" }),
        ("Save a queued prompt edit", "Ctrl+Enter"),
        ("Discard a queued prompt edit", "Escape"),
        ("Move a focused queue row", "Alt+↑ or Alt+↓"),
        ("Go to a line or position in the document reader", "Ctrl+G"),
        ("Focus go to line and column in the project text editor", "Ctrl+G"),
        ("Go to a cell or range in the focused Work table", "Ctrl+G"),
        ("Group selected layers in the focused Work canvas", "Ctrl+G"),
        ("Ungroup selected layers in the focused Work canvas", "Ctrl+Shift+G"),
        ("Preview a paste in the focused Work table", "Ctrl+V"),
        ("Next or previous match in document reader search", "F3 or Shift+F3"),
        ("Next or previous match in Sites source search", "F3 or Shift+F3"),
        ("Review the focused managed terminal command", "Ctrl+Enter"),
        ("Send one line from focused reviewed command input", "Ctrl+Enter"),
        ("Next or previous match in frozen terminal find", "F3 or Shift+F3; Enter or Shift+Enter"),
        ("Move between selected frozen terminal matches", "↑ or ↓ with match focused"),
        ("Copy the focused frozen terminal match", "Ctrl+C"),
    ] {
        if name == "Open Code home" { section = "Navigation"; }
        if name == "Search this chat" { section = "Chats"; }
        if name == "Toggle sidebar" { section = "Workspace"; }
        if name == "Browse composer commands" {section = "Commands and prompts";}
        if name == "Submit composer" { section = "Composer and queue"; }
        if name == "Go to a line or position in the document reader" { section = "Documents and Work"; }
        if name == "Review the focused managed terminal command" { section = "Managed terminal"; }
        if !shortcut_matches(name, key, section, &search) { continue; }
        if displayed != Some(section) {
            let expanded = keyboard.shortcut_group == Some(section);
            let id = SharedString::from(format!("ordinary.settings.shortcuts.group.{section}"));
            if search.trim().is_empty() {
                group = group.child(Button::new(id).ghost().w_full().h(px(38.))
                    .accessibility_label(section)
                    .child(div().flex().w_full().items_center().justify_between()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(section))
                        .child(gpui_kit::component::Icon::new(if expanded {ShellIcon::ChevronDown} else {ShellIcon::ChevronRight}).size(px(15.))))
                    .on_activate(false,cx.listener(move |view,_,_,cx|{
                        if view.section==Section::Appearance {
                            view.keyboard.shortcut_group=if expanded {None} else {Some(section)};
                            cx.notify();
                        }
                    })));
            } else {
                group=group.child(div().id(id).role(Role::Heading).pt_3().font_weight(FontWeight::SEMIBOLD).child(section));
            }
            displayed = Some(section);
        }
        count += 1;
        if search.trim().is_empty() && keyboard.shortcut_group != Some(section) {continue;}
        group = group.child(div().flex().items_center().gap_3().px_3().py_1()
            .child(div().flex_1().min_w_0().text_sm().child(name))
            .child(div().rounded_md().bg(cx.theme().muted).border_1().border_color(cx.theme().border)
                .px_2().py_1().text_xs().child(key)));
    }
    if count == 0 {
        group = group.child(div().id("ordinary.settings.shortcuts.empty").role(Role::Status)
            .child("No matching shortcuts. Change or clear the search."));
    }
    group
}

#[cfg(test)]
mod shortcut_help_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn recent_chord_requires_exact_modifiers() {
        assert!(recent_shortcut_key(&Keystroke::parse("ctrl-shift-j").unwrap()));
        assert!(!recent_shortcut_key(&Keystroke::parse("ctrl-j").unwrap()));
        assert!(!recent_shortcut_key(&Keystroke::parse("ctrl-shift-k").unwrap()));
    }
    #[::core::prelude::v1::test]
    fn filters_by_action_chord_and_group() {
        assert!(shortcut_matches("Search this chat", "Ctrl+F", "Workspace", "ctrl + f"));
        assert!(shortcut_matches("Search this chat", "Ctrl+F", "Workspace", "chat search"));
        assert!(shortcut_matches("Send one line", "Ctrl+Enter", "Managed terminal", "terminal"));
        assert!(!shortcut_matches("Search this chat", "Ctrl+F", "Workspace", "terminal"));
        assert!(shortcut_matches("Search this chat", "Ctrl+F", "Workspace", ""));
        assert!(shortcut_matches("Go to a cell or range in the focused Work table", "Ctrl+G", "Documents and Work", "ctrl+g"));
        assert!(shortcut_matches("Next or previous match in frozen terminal find", "F3 or Shift+F3; Enter or Shift+Enter", "Managed terminal", "f3"));
        assert!(shortcut_matches("Preview a paste in the focused Work table", "Ctrl+V", "Documents and Work", "ctrl+v"));
    }
}
