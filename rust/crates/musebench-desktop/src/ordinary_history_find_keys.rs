// Scope navigation to the chat-find input. Other editors own their own F3
// and the composer keeps its send shortcut while the search pane is open.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindKey {
    Step { forward: bool },
    Open,
    SwitchScope,
}

fn command(key: &Keystroke, loaded: bool) -> Option<FindKey> {
    let mods = &key.modifiers;
    if mods.alt || mods.platform { return None; }
    match key.key.as_str() {
        "f3" if !mods.control => Some(FindKey::Step { forward: !mods.shift }),
        "l" if mods.control && mods.shift => Some(FindKey::SwitchScope),
        "enter" if !loaded && mods.control && !mods.shift => Some(FindKey::Open),
        _ => None,
    }
}

// A passive, delayed search must not jump over a more recent manual scroll
// or a change to the user's follow setting. Explicit navigation still wins.
pub(super) fn reading_state(state: &ListState) -> (bool, ListOffset) {
    (state.is_following_tail(), state.logical_scroll_top())
}

impl OrdinaryStartupView {
    pub(super) fn chat_find_field(&self, cx: &mut Context<Self>) -> Div {
        let owner = self.history_owner();
        let loaded = self.history_tools.loaded_scope;
        let generation = self.local_cli.history_peer().map(|(p, _)| p.opened().command_id.clone());
        div().w_full().capture_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
            let Some(action) = command(&event.keystroke, loaded) else { return };
            let tools = &this.history_tools;
            if event.prefer_character_input || !w.is_visible() || !w.is_window_active()
                || this.section != Section::Code || this.closing || !tools.visible
                || tools.share_private() || tools.dataset_private() || tools.archive.is_some()
                || tools.recall.is_some() || this.session_browser_open()
                || tools.loaded_scope != loaded || owner.is_none() || this.history_owner() != owner
                || tools.field_owner != owner
                || this.local_cli.history_peer().map(|(p, _)| p.opened().command_id.clone()) != generation
                || !tools.input.read(cx).focus_handle(cx).is_focused(w)
                || native_composition()
                || tools.input.update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
            {
                return;
            }
            w.prevent_default();
            cx.stop_propagation();
            if event.is_held || this.busy_with_cli(this.local_cli.transitioning()) { return; }
            this.history_tools.pending_scan = None;
            match action {
                FindKey::Step { forward } => this.find_saved_message(forward, w, cx),
                FindKey::SwitchScope => this.switch_chat_find_scope(!loaded, w, cx),
                FindKey::Open if !this.busy() => {
                    if let Some(hit) = this.reviewed_history_hit(cx) {
                        this.open_history_hit(hit, w, cx);
                    }
                }
                _ => {}
            }
        })).child(Input::new(&self.history_tools.input).aria_label("Find text in this chat"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn chat_find_keys_keep_normal_enter_and_other_editor_shortcuts() {
        let key = |binding: &'static str, loaded| command(&Keystroke::parse(binding).unwrap(), loaded);
        for loaded in [true, false] {
            assert_eq!(key("f3", loaded), Some(FindKey::Step { forward: true }));
            assert_eq!(key("shift-f3", loaded), Some(FindKey::Step { forward: false }));
            assert_eq!(key("ctrl-shift-l", loaded), Some(FindKey::SwitchScope));
            for binding in ["enter", "shift-enter", "alt-f3", "ctrl-f3", "ctrl-shift-enter", "ctrl-l", "alt-shift-l"] {
                assert_eq!(key(binding, loaded), None);
            }
        }
        assert_eq!(key("ctrl-enter", false), Some(FindKey::Open));
        assert_eq!(key("ctrl-enter", true), None);
    }

    #[::core::prelude::v1::test]
    fn chat_find_keys_detect_manual_scroll_during_pending_search() {
        let state = ListState::new(4, ListAlignment::Top, px(100.));
        let before = reading_state(&state);
        state.scroll_to(ListOffset { item_ix: 2, offset_in_item: px(4.) });
        let moved = reading_state(&state);
        assert_ne!(before, moved);
        state.scroll_to(ListOffset { item_ix: 2, offset_in_item: px(7.) });
        assert_ne!(reading_state(&state), moved);
    }
}
