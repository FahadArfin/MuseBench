//! The text component emits Change only for committed text. Observe its
//! selection and marked range separately, including same-text composition.
use super::*;
use std::{cell::Cell, ops::Range, rc::Rc};

#[derive(Default)]
struct State {
    marked: Cell<bool>,
    commit: Cell<u64>,
    enter: Cell<bool>,
    at_end: Cell<bool>,
    selection: Cell<(usize, usize, bool)>,
}

// Marked text belongs to the input method. After composition has ended,
// suppress only the queued commit keys until their release/frame boundary.
fn defer_composer_binding(composing: bool, held: bool, pending_commit: bool, key: &str) -> Option<bool> {
    if composing { Some(false) }
    else if held || pending_commit { Some(matches!(key, "enter" | "tab" | "escape")) }
    else { None }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn composer_marked_input_keeps_candidate_keys_and_post_commit_guard() {
    for key in ["enter", "tab", "escape", "up", "down"] {
        assert_eq!(defer_composer_binding(true, false, false, key), Some(false));
    }
    assert_eq!(defer_composer_binding(false, true, false, "enter"), Some(true));
    assert_eq!(defer_composer_binding(false, false, true, "enter"), Some(true));
    assert_eq!(defer_composer_binding(false, false, true, "down"), Some(false));
    assert_eq!(defer_composer_binding(false, false, false, "enter"), None);
}

fn return_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_RETURN};
    // Only the current message queue, while this field owns focus. The
    // interceptor receives KeystrokeEvent, which has no key-repeat bit.
    unsafe { GetKeyState(i32::from(VK_RETURN.0)) < 0 }
}

pub(in crate::ordinary_startup_view) struct InputKeys {
    state: Rc<State>,
    _observed: Subscription,
    _shortcuts: Subscription,
    _blur: Subscription,
}

impl InputKeys {
    pub(in crate::ordinary_startup_view) fn new(
        input: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
        shortcut: impl Fn(&mut OrdinaryStartupView, &Entity<TextareaState>, &Keystroke,
            &mut Window, &mut Context<OrdinaryStartupView>) -> bool + 'static,
    ) -> Self {
        let state = Rc::new(State::default());
        let focus = input.read(cx).focus_handle(cx);
        let window_id = window.window_handle().window_id();
        let observed = state.clone();
        let watch = cx.observe_in(input, window, move |v, field, w, cx| {
            let marked = field.update(cx, |i, cx| i.marked_text_range(w, cx).is_some());
            let input = field.read(cx);
            let focused = input.focus_handle(cx).is_focused(w);
            let caret = input.selected_range();
            let multiple = input.has_multiple_selections();
            let at_end = !multiple && caret.is_empty() && caret.end == input.text().len();
            if marked || !at_end {v.dismiss_prompt_hint(&field);}
            let previous = observed.marked.replace(marked);
            let selection = (caret.start, caret.end, multiple);
            let changed_selection = observed.selection.replace(selection) != selection;
            if observed.at_end.replace(at_end) != at_end || previous != marked || changed_selection { cx.notify(); }
            if previous && !marked && focused {
                // The IME result can precede a queued Enter in the same
                // dispatch. Require the key to come up before another submit.
                observed.enter.set(return_down());
                let commit = observed.commit.get().wrapping_add(1).max(1);
                observed.commit.set(commit);
                let pending = observed.clone();
                let view = cx.weak_entity();
                w.on_next_frame(move |_, cx| {
                    if pending.commit.get() == commit {
                        pending.commit.set(0);
                        let _ = view.update(cx, |_, cx| cx.notify());
                    }
                });
            }
        });
        let blur = state.clone();
        let lost = cx.on_blur(&focus, window, move |_, _, cx| {
            blur.enter.set(false);
            cx.notify();
        });
        let target = cx.weak_entity();
        let field = input.downgrade();
        let keys = state.clone();
        let binding = cx.intercept_keystrokes(move |event, w, cx| {
            let key = &event.keystroke;
            if w.window_handle().window_id() != window_id || !focus.is_focused(w)
                || event.input_preference != InputPreference::KeyBindings
                || !(key.key == "v" && key.modifiers.control
                    || cfg!(feature = "standalone") && key.key == "d" && key.modifiers.control
                        && !key.modifiers.alt && !key.modifiers.platform
                    || matches!(key.key.as_str(), "enter" | "tab" | "escape" | "up" | "down"
                    | "left" | "right" | "home" | "end" | "pageup" | "pagedown"))
            { return; }
            let Some(field) = field.upgrade() else { return };
            let enter = key.key == "enter";
            let marked = field.update(cx, |i, cx| i.marked_text_range(w, cx).is_some());
            let composing = marked || super::super::shortcuts::native_composition();
            let held = enter && keys.enter.get() && return_down();
            let handled = if let Some(handled) = defer_composer_binding(composing, held, keys.commit.get() != 0, key.key.as_str()) {
                handled
            } else if !w.is_window_active() || !w.is_visible()
                || field.read(cx).presentation().is_disabled()
                || field.read(cx).presentation().is_readonly() && key.key != "escape" {
                false
            } else {
                target.update(cx, |v, cx| v.prompt_hint_key(&field,key,w,cx)||shortcut(v, &field, key, w, cx)).unwrap_or(false)
            };
            if handled {
                if enter { keys.enter.set(return_down()); }
                w.prevent_default();
                cx.stop_propagation();
            }
        });
        Self { state, _observed: watch, _shortcuts: binding, _blur: lost }
    }

    pub(in crate::ordinary_startup_view) fn container(&self) -> Div {
        let state = self.state.clone();
        div().w_full().on_key_up(move |event, _, _| {
            if event.keystroke.key == "enter" { state.enter.set(false); }
        })
    }

    // Used when calculating the available actions during layout. Recheck
    // marked_text_range on activation, including changes since the last frame.
    pub(in crate::ordinary_startup_view) fn pending(&self) -> bool {
        self.state.marked.get() || self.state.commit.get() != 0
    }

    pub(in crate::ordinary_startup_view) fn composing(
        &self, field: &Entity<TextareaState>, w: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    ) -> bool {
        self.state.commit.get() != 0
            || field.update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
            || field.read(cx).focus_handle(cx).is_focused(w) && super::super::shortcuts::native_composition()
    }
}

pub(in crate::ordinary_startup_view) fn submit_key(v: &OrdinaryStartupView, key: &Keystroke) -> bool {
    key.key == "enter" && !key.modifiers.alt && !key.modifiers.platform
        && (key.modifiers.control || !key.modifiers.shift
            && v.appearance.review.as_ref().is_some_and(|r| r.value.enter_to_send))
}

pub(in crate::ordinary_startup_view) fn last_queue_key(key: &Keystroke, range: Range<usize>) -> bool {
    key.key == "up" && key.modifiers.alt && !key.modifiers.control
        && !key.modifiers.shift && !key.modifiers.platform && range == (0..0)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn queue_edit_shortcut_requires_only_alt_up_and_an_empty_selection_at_zero() {
    let key = Keystroke::parse("alt-up").unwrap();
    assert!(last_queue_key(&key, 0..0));
    assert!(!last_queue_key(&key, 0..1));
    assert!(!last_queue_key(&key, 1..1));
    for chord in ["up", "alt-down", "alt-shift-up", "ctrl-alt-up"] {
        assert!(!last_queue_key(&Keystroke::parse(chord).unwrap(), 0..0));
    }
}

pub(in crate::ordinary_startup_view) fn queue_key(key: &Keystroke) -> bool {
    key.key == "enter" && key.modifiers.alt && !key.modifiers.control
        && !key.modifiers.shift && !key.modifiers.platform
}

pub(in crate::ordinary_startup_view) enum EditKey { Save, Discard }

pub(in crate::ordinary_startup_view) fn edit_key(key: &Keystroke) -> Option<EditKey> {
    if key.modifiers.alt || key.modifiers.platform || key.modifiers.shift { return None; }
    match key.key.as_str() {
        "enter" if key.modifiers.control => Some(EditKey::Save),
        "escape" if !key.modifiers.control => Some(EditKey::Discard),
        _ => None,
    }
}

// Both queue views use the authenticated Move operation of the button on
// the same row. Keep key repeat from stepping through later queue snapshots.
pub(in crate::ordinary_startup_view) fn queue_move(
    event: &KeyDownEvent, window: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    rows: &[musebench_platform::ordinary_profile::SavedQueueRow], index: usize,
) -> Option<musebench_platform::ordinary_profile::SavedQueueChange> {
    let key = &event.keystroke;
    if !key.modifiers.alt || key.modifiers.control || key.modifiers.platform || key.modifiers.shift
        || event.prefer_character_input || !matches!(key.key.as_str(), "up" | "down")
        || !window.is_window_active() || !window.is_visible() || super::super::shortcuts::native_composition()
    { return None; }
    window.prevent_default();
    cx.stop_propagation();
    if event.is_held { return None; }
    let row = rows.get(index)?;
    let before = match key.key.as_str() {
        "up" => Some(rows.get(index.checked_sub(1)?)?.id.clone()),
        "down" if index + 1 < rows.len() => rows.get(index + 2).map(|r| r.id.clone()),
        _ => return None,
    };
    Some(musebench_platform::ordinary_profile::SavedQueueChange::Move { item: row.id.clone(), before })
}

// GPUI selections use UTF-8 byte offsets. Keep every caret's direction
// and the active selection order. The native text adapter owns UTF-16.
const MAX_INTERRUPTED_CARETS: usize = 256;
const MAX_INTERRUPTED_BYTES: usize = 512 * 1024;

#[cfg(feature = "standalone")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SelectionCommand { Next, Skip, PreviousSelected, NextSelected, Clear }

/// Selection commands are exact, case-sensitive and operate on UTF-8
/// offsets. Preserve the active range first and each existing direction.
#[cfg(feature = "standalone")]
pub(super) fn next_selection_set(
    value: &str, selections: &[(Range<usize>, bool)], command: SelectionCommand,
) -> Option<Vec<(Range<usize>, bool)>> {
    use unicode_segmentation::UnicodeSegmentation;
    let (active,reversed)=selections.first()?;
    if command==SelectionCommand::Clear {
        return (selections.len()>1).then(||vec![(active.clone(),*reversed)]);
    }
    if value.len()>MAX_INTERRUPTED_BYTES || selections.len()>MAX_INTERRUPTED_CARETS {
        return None;
    }
    let needle=value.get(active.clone())?;
    if needle.is_empty() {
        // Ctrl+D first selects the word at a lone caret. Subsequent use
        // adds exact occurrences. Never reinterpret mixed empty carets.
        if command!=SelectionCommand::Next || selections.len()!=1 {return None;}
        let (start,word)=value.unicode_word_indices().find(|(start,word)|
            *start<=active.start && active.start<*start+word.len())
            .or_else(||value.unicode_word_indices().find(|(start,word)|
                *start+word.len()==active.start))?;
        return Some(vec![(start..start+word.len(),false)]);
    }
    if command==SelectionCommand::Next && selections.len()>=MAX_INTERRUPTED_CARETS
        || selections.iter().any(|(range,_)|value.get(range.clone())!=Some(needle)) {
        return None;
    }

    if matches!(command, SelectionCommand::PreviousSelected | SelectionCommand::NextSelected) {
        if selections.len() < 2 { return None; }
        // Activate the neighboring selected occurrence in document order,
        // wrapping at either end without changing any selected bytes.
        let mut order = (0..selections.len()).collect::<Vec<_>>();
        order.sort_unstable_by_key(|&index| selections[index].0.start);
        let active_index = order.iter().position(|&index| index == 0)?;
        let next_index = if command == SelectionCommand::NextSelected {
            (active_index + 1) % order.len()
        } else {
            (active_index + order.len() - 1) % order.len()
        };
        let mut result = selections.to_vec();
        let selected = result.remove(order[next_index]);
        result.insert(0, selected);
        return Some(result);
    }

    // Search only the gaps between existing selections. This avoids skipping
    // a legal match because an earlier overlapping substring was rejected.
    let mut ordered=selections.iter().map(|(range,_)|range.clone()).collect::<Vec<_>>();
    ordered.sort_unstable_by_key(|range|(range.start,range.end));
    let mut gaps=Vec::new();
    let mut end=0;
    for range in ordered {
        if range.start<end {return None;}
        if end<range.start {gaps.push(end..range.start);}
        end=range.end;
    }
    if end<value.len() {gaps.push(end..value.len());}
    // Start at the active selection and wrap to earlier matches once.
    gaps.sort_unstable_by_key(|gap|(gap.start<active.end,gap.start));
    let bytes=value.as_bytes();
    let boundary=|offset:usize| offset==0 || offset==bytes.len()
        || !(bytes[offset-1]==b'\r' && bytes[offset]==b'\n');
    let candidate=gaps.into_iter().find_map(|gap|{
        value.get(gap.clone())?.match_indices(needle).find_map(|(offset,_)|{
            let start=gap.start+offset;
            let end=start+needle.len();
            (boundary(start)&&boundary(end)).then_some(start..end)
        })
    })?;
    let mut result=selections.to_vec();
    if command==SelectionCommand::Skip {
        result[0]=(candidate,*reversed);
    } else {
        result.insert(0,(candidate,*reversed));
    }
    Some(result)
}
#[cfg(all(test,feature = "standalone"))]
#[::core::prelude::v1::test]
fn composer_occurrence_commands_preserve_active_order_and_wrap() {
    let text="café café café";
    let selected=next_selection_set(text,&[(2..2,false)],SelectionCommand::Next).unwrap();
    assert_eq!(selected,vec![(0..5,false)]);
    let two=next_selection_set(text,&selected,SelectionCommand::Next).unwrap();
    assert_eq!(two,vec![(6..11,false),(0..5,false)]);
    let skipped=next_selection_set(text,&two,SelectionCommand::Skip).unwrap();
    assert_eq!(skipped,vec![(12..17,false),(0..5,false)]);
    let all=next_selection_set(text,&skipped,SelectionCommand::Next).unwrap();
    assert_eq!(all,vec![(6..11,false),(12..17,false),(0..5,false)]);
    assert!(next_selection_set(text,&all,SelectionCommand::Next).is_none());
    let next = next_selection_set(text, &[(12..17,true),(0..5,false),(6..11,true)], SelectionCommand::NextSelected).unwrap();
    assert_eq!(next, vec![(0..5,false),(12..17,true),(6..11,true)]);
    let previous = next_selection_set(text, &next, SelectionCommand::PreviousSelected).unwrap();
    assert_eq!(previous, vec![(12..17,true),(0..5,false),(6..11,true)]);
    assert!(next_selection_set(text, &[(0..5,false)], SelectionCommand::NextSelected).is_none());
    assert!(next_selection_set(text, &[(0..5,false),(6..6,false)], SelectionCommand::PreviousSelected).is_none());
    assert_eq!(next_selection_set(text,&all,SelectionCommand::Clear).unwrap(),vec![(6..11,false)]);
    assert!(next_selection_set(text,&[(6..11,false),(0..1,false)],SelectionCommand::Next).is_none());
}

#[cfg(all(test,feature = "standalone"))]
#[::core::prelude::v1::test]
fn composer_occurrence_commands_only_select_complete_nonoverlapping_ranges() {
    let text="aaaaaa aa";
    let selections=vec![(2..4,true),(0..2,false)];
    assert_eq!(next_selection_set(text,&selections,SelectionCommand::Next).unwrap(),
        vec![(4..6,true),(2..4,true),(0..2,false)]);
    let text="\r x\r\n y\r";
    assert_eq!(next_selection_set(text,&[(0..1,true)],SelectionCommand::Next).unwrap(),
        vec![(7..8,true),(0..1,true)]);
}
pub(super) struct SelectionSnapshot {
    owner: Selection,
    input: Entity<TextareaState>,
    scope: Rc<()>,
    value: SharedString,
    selections: Vec<(Range<usize>, bool)>,
}

impl SelectionSnapshot {
    pub(super) fn capture(composer: &Composer, cx: &App) -> Option<Self> {
        if composer.keys.pending() || super::super::shortcuts::native_composition() {
            return None;
        }
        let field = composer.input.read(cx);
        let value = field.value();
        if value.len() > MAX_INTERRUPTED_BYTES {
            return None;
        }
        let selections = field.selection_ranges_bounded(MAX_INTERRUPTED_CARETS)?;
        if selections.iter().any(|(range, _)| value.get(range.clone()).is_none()) {
            return None;
        }
        Some(Self {
            owner: composer.bound.clone()?,
            input: composer.input.clone(),
            scope: composer.selection_scope.clone(),
            value,
            selections,
        })
    }

    pub(super) fn restore(self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some(before_restore) = self.input.read(cx).selection_ranges_bounded(MAX_INTERRUPTED_CARETS) else {
            return;
        };
        let view = cx.weak_entity();
        let previous = w.focused(cx);
        w.on_next_frame(move |w, cx| {
            let _ = view.update(cx, |v, cx| {
                if !w.is_visible() || !w.is_window_active() || !v.composer_available()
                    || v.selected.as_ref() != Some(&self.owner)
                    || v.saved.sidebar.active.as_ref() != Some(&self.owner)
                    || v.composer.bound.as_ref() != Some(&self.owner)
                    || v.composer.input != self.input
                    || !Rc::ptr_eq(&v.composer.selection_scope, &self.scope)
                    || v.composer.skills.open() || v.composer.keys.pending()
                    || super::super::shortcuts::native_composition() || v.composer.composing(w, cx)
                    || self.input.read(cx).value() != self.value
                    || self.input.read(cx).selection_ranges_bounded(MAX_INTERRUPTED_CARETS).as_ref() != Some(&before_restore)
                    || w.focused(cx).is_some_and(|f| Some(&f) != previous.as_ref())
                    || self.input.read(cx).focus_handle(cx).is_focused(w)
                { return; }
                self.input.update(cx, |i, cx| {
                    if i.presentation().is_disabled() || i.presentation().is_readonly() { return; }
                    if i.restore_selection_ranges_bounded(&self.selections, MAX_INTERRUPTED_CARETS, cx) {
                        i.focus(w, cx);
                        w.notify_text_selection_changed(i.presentation().focus_handle());
                    }
                });
            });
        });
    }
}
