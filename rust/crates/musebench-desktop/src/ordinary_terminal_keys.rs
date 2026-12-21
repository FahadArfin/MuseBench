//! Stateless allowlist for a separately authorized, focused PTY session.
//! GPUI reports symbolic lowercase names in `keystroke.key`; never forward
//! `key_char`, text input, clipboard contents, or arbitrary escape sequences.
//! The caller must establish active ownership and reliably track IME composition;
//! if composition state is unknown, pass `true` and reject the event.

use gpui_kit::KeyDownEvent;

/// Cursor-key mode established by the terminal parser from DEC DECCKM (CSI ? 1 h/l).
/// Unknown or untrusted parser state must not be guessed by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CursorKeyMode { Normal, Application }

/// Encode one unmodified physical key. This does not grant authority or write.
/// `ime_active_or_unknown` must be true during composition or when its state
/// cannot be established. Held-key repeats and character-preferred events fail closed.
pub(super) fn reviewed_pty_key(event: &KeyDownEvent, ime_active_or_unknown: bool, mode: CursorKeyMode) -> Option<&'static [u8]> {
    if ime_active_or_unknown || event.is_held || event.prefer_character_input
        || event.keystroke.modifiers.modified() {
        return None;
    }
    encode_plain_key(&event.keystroke.key, mode)
}

fn encode_plain_key(key: &str, mode: CursorKeyMode) -> Option<&'static [u8]> {
    if mode == CursorKeyMode::Application {
        match key {
            "up" => return Some(b"\x1bOA"),
            "down" => return Some(b"\x1bOB"),
            "right" => return Some(b"\x1bOC"),
            "left" => return Some(b"\x1bOD"),
            "home" => return Some(b"\x1bOH"),
            "end" => return Some(b"\x1bOF"),
            _ => {}
        }
    }
    Some(match key {
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        "home" => b"\x1b[H",
        "end" => b"\x1b[F",
        "pageup" => b"\x1b[5~",
        "pagedown" => b"\x1b[6~",
        "delete" => b"\x1b[3~",
        "enter" => b"\r",
        "escape" => b"\x1b",
        _ => return None,
    })
}

/// Maximum UTF-8 bytes accepted for a single explicitly reviewed paste.
const MAX_PASTE_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PasteReview { SingleLine, Multiline }

/// Inspect borrowed clipboard text without retaining, logging, or sending it.
/// LF is the only allowed control; CR, escape, tabs, bidi formatting and other
/// controls are rejected. Multiline review must warn that line breaks may run commands.
pub(super) fn inspect_pty_paste(text: &str) -> Option<PasteReview> {
    if text.is_empty() || text.len() > MAX_PASTE_BYTES || text.chars().any(|c|
        (c.is_control() && c != '\n') || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')) {
        return None;
    }
    Some(if text.contains('\n') { PasteReview::Multiline } else { PasteReview::SingleLine })
}

/// Identity supplied by the session owner; all counters must change on replacement,
/// focus loss, or revocation. Never derive these from clipboard contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PasteContext {
    pub session: u64,
    pub owner: u64,
    pub focus_generation: u64,
}

/// One review for one exact clipboard value and one session context. Do not log
/// or expose this object. Dropping it invalidates the review.
pub(super) struct PasteGrant {
    context: PasteContext,
    text: String,
    multiline: bool,
}
impl PasteGrant {
    pub(super) fn review(text: &str, context: PasteContext, allow_multiline: bool) -> Option<Self> {
        match inspect_pty_paste(text)? {
            PasteReview::Multiline if !allow_multiline => return None,
            _ => {}
        }
        Some(Self { context, text: text.to_owned(), multiline: allow_multiline })
    }

    /// Consumes the grant even on rejection. The closure must atomically check
    /// context and enqueue bytes under the same session lock as revocation;
    /// checking before calling this method alone leaves a check-to-send race.
    pub(super) fn deliver(self, current_text: &str,
        enqueue_if_current: impl FnOnce(PasteContext, &[u8]) -> bool) -> bool {
        if current_text != self.text || inspect_pty_paste(current_text).is_none()
            || (!self.multiline && current_text.contains('\n')) { return false; }
        enqueue_if_current(self.context, current_text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Keystroke, Modifiers};

    fn event(key: &str) -> KeyDownEvent {
        KeyDownEvent { keystroke: Keystroke { key: key.into(), ..Default::default() },
            is_held: false, prefer_character_input: false }
    }

    #[::core::prelude::v1::test]
    fn only_reviewed_navigation_keys_encode() {
        for (key, bytes) in [("up", &b"\x1b[A"[..]), ("down", b"\x1b[B"),
            ("left", b"\x1b[D"), ("right", b"\x1b[C"), ("home", b"\x1b[H"),
            ("end", b"\x1b[F"), ("pageup", b"\x1b[5~"), ("pagedown", b"\x1b[6~"),
            ("delete", b"\x1b[3~"), ("enter", b"\r"), ("escape", b"\x1b")] {
            assert_eq!(reviewed_pty_key(&event(key), false, CursorKeyMode::Normal), Some(bytes));
        }
        for key in ["a", "tab", "backspace", "insert", "paste", "Up", "\x1b[A", ""] {
            assert_eq!(reviewed_pty_key(&event(key), false, CursorKeyMode::Normal), None);
        }
    }

    #[::core::prelude::v1::test]
    fn application_cursor_mode_uses_ss3() {
        for (key, bytes) in [("up", &b"\x1bOA"[..]), ("down", b"\x1bOB"),
            ("right", b"\x1bOC"), ("left", b"\x1bOD"), ("home", b"\x1bOH"), ("end", b"\x1bOF"),
            ("pageup", b"\x1b[5~"), ("enter", b"\r")] {
            assert_eq!(reviewed_pty_key(&event(key), false, CursorKeyMode::Application), Some(bytes));
        }
    }

    #[::core::prelude::v1::test]
    fn paste_requires_exact_review_and_explicit_multiline_consent() {
        let context=PasteContext { session:1, owner:2, focus_generation:3 };
        assert_eq!(inspect_pty_paste("hello"), Some(PasteReview::SingleLine));
        assert!(PasteGrant::review("hello",context,false).unwrap().deliver("hello",|c,b| c==context && b==b"hello"));
        assert!(!PasteGrant::review("hello",context,false).unwrap().deliver("changed",|_,_| panic!("stale clipboard")));
        assert!(PasteGrant::review("one\ntwo",context,false).is_none());
        assert!(PasteGrant::review("one\ntwo",context,true).unwrap().deliver("one\ntwo",|_,_| true));
        for text in ["", "a\r\nb", "a\x1b[200~", "a\tb", "a\u{202e}b"] {
            assert_eq!(inspect_pty_paste(text), None);
        }
        assert!(inspect_pty_paste(&"x".repeat(MAX_PASTE_BYTES)).is_some());
        assert!(inspect_pty_paste(&"x".repeat(MAX_PASTE_BYTES + 1)).is_none());
    }

    #[::core::prelude::v1::test]
    fn paste_rejects_changed_session_owner_and_focus_at_enqueue() {
        let context=PasteContext { session:1, owner:2, focus_generation:3 };
        for changed in [PasteContext { session:4, ..context }, PasteContext { owner:4, ..context },
            PasteContext { focus_generation:4, ..context }] {
            assert!(!PasteGrant::review("x",context,false).unwrap().deliver("x",|expected,_| expected==changed));
        }
        assert!(!PasteGrant::review("x",context,false).unwrap().deliver("x",|_,_| false));
    }

    #[::core::prelude::v1::test]
    fn modifiers_composition_and_repeats_are_rejected() {
        for modifiers in [Modifiers { control: true, ..Default::default() },
            Modifiers { alt: true, ..Default::default() },
            Modifiers { shift: true, ..Default::default() },
            Modifiers { platform: true, ..Default::default() },
            Modifiers { function: true, ..Default::default() }] {
            let mut e = event("up"); e.keystroke.modifiers = modifiers;
            assert_eq!(reviewed_pty_key(&e, false, CursorKeyMode::Normal), None);
        }
        let mut e = event("enter");
        assert_eq!(reviewed_pty_key(&e, true, CursorKeyMode::Normal), None);
        e.is_held = true; assert_eq!(reviewed_pty_key(&e, false, CursorKeyMode::Normal), None);
        e.is_held = false; e.prefer_character_input = true;
        assert_eq!(reviewed_pty_key(&e, false, CursorKeyMode::Normal), None);
    }
}
