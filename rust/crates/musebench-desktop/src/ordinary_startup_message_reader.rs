//! One local reader for the selected chat. The bounded history row always
//! retains its own part so leaving the reader never needs to page back.
use super::*;
use crate::ordinary_message_text::SourceReader;
use gpui_kit::component::input::TextareaState;
use gpui_kit::assets::IconName as ShellIcon;

#[derive(Clone, PartialEq)]
struct Target {
    owner: Selection,
    id: String,
    revision: String,
    offset: usize,
}

impl Target {
    fn matches(&self, row: &Message) -> bool {
        self.id == row.id && self.revision == row.revision && self.offset == row.offset
    }

    fn index(&self, view: &OrdinaryStartupView) -> Option<usize> {
        if view.section != Section::Code || view.document_viewer.is_some()
            || view.closing || view.selected.as_ref() != Some(&self.owner)
        {
            return None;
        }
        view.messages.iter().position(|m| self.matches(m))
    }
}

pub(in crate::ordinary_startup_view) struct Reader {
    target: Target,
    content: Content,
}

#[path = "ordinary_message_chart.rs"]
mod chart;

enum Content {
    Chart(chart::Chart),
    Formatted(SharedString, FocusHandle),
    Source { reader: SourceReader, complete: bool },
}

fn can_expand(row: &Message, formatted: bool) -> bool {
    !row.capture_truncated && row.text_length > BODY_UNITS
        && (row.role == "assistant" || !formatted && matches!(row.role.as_str(), "user" | "system"))
}

// Keep controls outside the bubble so the text retains its normal selection
// and wrapping behavior. Assistant replies occupy the full reading column.
fn message_surface(message: &Message, body: AnyElement, cx: &App) -> AnyElement {
    if message.role == "user" {
        return div().w_full().flex().justify_end().child(
            div().max_w(relative(0.86)).min_w_0().px(px(17.)).py(px(11.))
                .rounded(px(18.)).bg(cx.theme().muted).text_size(px(14.))
                .line_height(relative(1.7)).child(body),
        ).into_any_element();
    }
    div().w_full().min_w_0().py_2().text_size(px(15.))
        .line_height(relative(1.65)).child(body).into_any_element()
}

// Keep warnings and other non-routine notices visible without a speaker card.
fn system_surface(body: AnyElement, actions: Div, cx: &App) -> AnyElement {
    div().w_full().min_w_0().flex().items_start().gap_2().py_1()
        .child(div().flex_1().min_w_0().border_l_2().border_color(cx.theme().border)
            .pl_3().text_size(px(13.)).text_color(cx.theme().foreground)
            .line_height(relative(1.6)).child(body))
        .child(actions).into_any_element()
}

fn checked_reply(row: &Message, source: String, formatted: bool) -> Option<SharedString> {
    // A continuation can start inside a fence, HTML block, table or reference.
    // Never interpret a single part or a truncated capture as a full document.
    if !can_expand(row, formatted) || source.encode_utf16().count() != row.text_length {
        return None;
    }
    Some(source.into())
}

// SQLite paging and search use UTF-16. The editor uses byte offsets and
// treats CRLF as a single cursor step. A page may start on a low surrogate.
fn selection_range(text: &str, part: usize, matched: Option<&(usize, String)>) -> std::ops::Range<usize> {
    let byte_at = |target: usize| {
        let mut units = 0;
        for (at, ch) in text.char_indices() {
            units += ch.len_utf16();
            if units > target {
                return if ch == '\n' && text[..at].ends_with('\r') { at - 1 } else { at };
            }
        }
        text.len()
    };
    if let Some((offset, query)) = matched {
        let at = byte_at(*offset);
        if !query.is_empty() && text[at..].starts_with(query) && text[..at].encode_utf16().count() == *offset {
            let end = at + query.len();
            if !(query.ends_with('\r') && text[end..].starts_with('\n')) {
                return at..end;
            }
        }
    }
    let at = byte_at(part);
    at..at
}

// A part starting with a low surrogate displays the whole scalar from the
// preceding part. Its visible origin is then one UTF-16 unit earlier.
fn visible_origin(offset: usize, raw: &str, displayed: &str) -> usize {
    if raw.starts_with(char::REPLACEMENT_CHARACTER)
        && displayed.chars().next().is_some_and(|ch| ch.len_utf16() == 2)
    {
        offset.saturating_sub(1)
    } else {
        offset
    }
}

fn read_only_text(
    text: &str,
    window: &mut Window,
    cx: &mut Context<TextareaState>,
) -> TextareaState {
    let mut field = TextareaState::new(window, cx).auto_grow(3, 10);
    field.set_value(text.to_owned(), window, cx);
    field.set_readonly(true, cx);
    field
}

#[cfg(test)]
mod tests {
    use super::{selection_range, visible_origin};

    #[::core::prelude::v1::test]
    fn saved_history_navigation_selection_tracks_utf16_matches_and_split_pages() {
        let text = format!("{}🌙after\r\nlast", "A".repeat(11999));
        assert_eq!(selection_range(&text, 12000, None), 11999..11999);
        let origin = visible_origin(12000, "�after", "🌙after");
        assert_eq!(origin, 11999);
        assert_eq!(visible_origin(12000, "🌙after", "🌙after"), 12000);
        assert_eq!(visible_origin(12000, "�after", "�after"), 12000);
        let hit = (12001, String::from("after"));
        assert_eq!(selection_range("🌙after", 0, Some(&(hit.0 - origin, hit.1.clone()))), 4..9);
        assert_eq!(&text[selection_range(&text, 12000, Some(&hit))], "after");
        let across = (11997, String::from("AA🌙after"));
        assert_eq!(&text[selection_range(&text, 0, Some(&across))], "AA🌙after");
        assert_eq!(selection_range("a\r\nb", 2, None), 1..1);
        assert_eq!(selection_range("a\r\nb", 3, Some(&(1, "\r".into()))), 3..3);
        assert_eq!(selection_range(&text, 12000, Some(&(1, "changed".into()))), 11999..11999);
    }
}

impl OrdinaryStartupView {
    pub(super) fn active_message_reader(&self, row: &Message) -> bool {
        self.response_actions.reader.as_ref().is_some_and(|reader| {
            self.selected.as_ref() == Some(&reader.target.owner) && reader.target.matches(row)
        })
    }

    pub(in crate::ordinary_startup_view) fn discard_stale_message_reader(&mut self) {
        if self.response_actions.reader.as_ref().is_some_and(|r| r.target.index(self).is_none()) {
            self.response_actions.reader = None;
        }
    }

    fn change_message_reader(&mut self, target: Target, content: Option<Content>, cx: &mut Context<Self>) {
        let Some(index) = target.index(self) else { return };
        if let Some(previous) = self.response_actions.reader.take() {
            if let Some(i) = previous.target.index(self) {
                self.history_viewport.state.remeasure_items(i..i + 1);
            }
        }
        self.response_actions.reader = content.map(|content| Reader { target, content });
        self.history_viewport.state.remeasure_items(index..index + 1);
        self.history_viewport.state.scroll_to(ListOffset { item_ix: index, offset_in_item: px(0.) });
        cx.notify();
    }

    fn close_message_reader(&mut self, target: &Target, w: &mut Window, cx: &mut Context<Self>) {
        if self.response_actions.reader.as_ref().is_some_and(|r| &r.target == target) {
            self.change_message_reader(target.clone(), None, cx);
            self.keyboard.history.focus(w, cx);
        }
    }

    fn select_saved_text(&mut self, target: Target, w: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = target.index(self) else { return };
        let row = &self.messages[index];
        let text = row.display_text.as_ref().unwrap_or(&row.text).clone();
        self.open_selection_field(target, &text, false, w, cx);
    }

    fn open_selection_field(&mut self, target: Target, text: &str, complete: bool, w: &mut Window, cx: &mut Context<Self>) {
        if text.is_empty() { return; }
        let field = cx.new(|cx| read_only_text(text, w, cx));
        if field.read(cx).value().as_ref() != text {
            self.status = "The selection field could not preserve this text.".into();
            cx.notify();
            return;
        }
        let owner = cx.weak_entity();
        let source = SourceReader::new(field.clone(), text, move |entity, cx| {
            owner.upgrade().is_some_and(|owner| {
                let view = owner.read(cx);
                view.response_actions.reader.as_ref().is_some_and(|r| {
                    matches!(&r.content, Content::Source { reader, .. } if reader.owns(entity))
                        && r.target.index(view).is_some()
                })
            })
        });
        let Some(i) = target.index(self) else { return };
        let row = &self.messages[i];
        let origin = visible_origin(row.offset, &row.text, row.loaded_body());
        let hit = self.loaded_reader_hit(row)
            .and_then(|(start, spelling)| Some((origin.checked_add(start)?, spelling)))
            .or_else(|| row.matched.clone());
        let range = if complete {
            Some(selection_range(text, target.offset, hit.as_ref()))
        } else {
            hit.and_then(|(start, spelling)| {
                let local = (start.checked_sub(origin)?, spelling);
                let range = selection_range(text, 0, Some(&local));
                (!range.is_empty()).then_some(range)
            })
        };
        self.change_message_reader(target, Some(Content::Source { reader: source, complete }), cx);
        field.update(cx, |input, cx| {
            input.focus(w, cx);
            if let Some(range) = range {
                input.set_selected_range_with_direction(range, false, cx);
                w.notify_text_selection_changed(input.presentation().focus_handle());
            }
        });
    }

    fn open_complete_message(&mut self, target: Target, formatted: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = target.index(self) else { return };
        if self.busy() || self.saved.sidebar.active.as_ref() != Some(&target.owner)
            || !can_expand(&self.messages[i], formatted)
        {
            return;
        }
        let Some(task) = target.owner.task_id.clone() else { return };
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let request = target.clone();
        let role = self.messages[i].role.clone();
        self.loading = true;
        self.status = "Opening the complete saved message…".into();
        let job = cx.background_executor().spawn(async move {
            OrdinaryWorker::read_complete_saved_message(
                profile, &request.owner.project_id, &task, &request.id, &request.revision, &role,
                Instant::now() + READ_BUDGET,
            ).ok().flatten()
        });
        cx.spawn_in(w, async move |this, cx| {
            let text = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                if !Arc::ptr_eq(&expected_profile, &view.saved.profile) { return; }
                view.loading = false;
                cx.notify();
                let Some(index) = target.index(view) else { return };
                if view.saved.sidebar.active.as_ref() != Some(&target.owner) { return; }
                let Some(body) = text.and_then(|s| checked_reply(&view.messages[index], s, formatted)) else {
                    view.status = "The complete message changed or could not be read. The saved part is still available.".into();
                    return;
                };
                view.status = "Saved messages".into();
                if !formatted {
                    view.open_selection_field(target, &body, true, w, cx);
                    return;
                }
                let focus = cx.focus_handle();
                view.change_message_reader(target, Some(Content::Formatted(body, focus.clone())), cx);
                focus.focus(w, cx);
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn saved_message_reader(
        &self,
        message: &Message,
        body: &str,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> (String, AnyElement, Option<Div>) {
        let speaker = match message.role.as_str() {
            "user" => "You",
            "assistant" => "Muse",
            "system" => "Chat notice",
            _ => "Message",
        };
        let label = format!("{speaker} · {body}");
        let Some(owner) = self.selected.clone() else {
            return (label, div().child(body.to_owned()).into_any_element(), None);
        };
        let target = Target {
            owner, id: message.id.clone(), revision: message.revision.clone(), offset: message.offset,
        };
        let current = self.response_actions.reader.as_ref().filter(|r| r.target == target);
        let multiple = message.text_length > BODY_UNITS;
        let mut actions = div().flex().flex_wrap().items_center().gap(px(2.));
        if message.role == "user" { actions = actions.justify_end(); }
        let mut panel = div().w_full().min_w_0().flex().flex_col().gap_1();
        if let Some(reader) = current {
            let close = target.clone();
            let back = if multiple {
                format!("Back to part {}", message.offset / BODY_UNITS + 1)
            } else {
                "Back to message".into()
            };
            actions = actions.child(Button::new(SharedString::from(format!("ordinary.reader.{}.close", message.id))).ghost().compact()
                .label(back).on_activate(false, cx.listener(move |v, _, w, cx| v.close_message_reader(&close, w, cx))));
            let (name, content) = match &reader.content {
                Content::Chart(chart) => {
                    actions = actions.child(div().text_sm().child("Local chart · Esc to close"));
                    let view = div().w_full().min_w_0().flex().flex_col().gap_2()
                        .child(chart.render(&target, cx))
                        .child("Source reply")
                        .child(message_body::render(message, body, None, cx));
                    ("Chart and source reply".to_owned(), view.into_any_element())
                }
                Content::Formatted(text, focus) => {
                    actions = actions.child(div().text_sm().child("Complete reply · Esc to close"));
                    let view = div().id("ordinary.reader.formatted")
                        .track_focus(focus).w_full().min_w_0()
                        .child(message_body::render(message, body, Some(text), cx));
                    ("Complete formatted reply".to_owned(), view.into_any_element())
                }
                Content::Source { reader: source, complete } => {
                    let name = if *complete {
                        format!("Read-only complete saved message · {}", message.role)
                    } else if multiple {
                        format!("Read-only saved text · part {} of {}", message.offset / BODY_UNITS + 1, message.text_length.div_ceil(BODY_UNITS))
                    } else { "Read-only saved message text".into() };
                    actions = actions.child(div().text_sm().child("Ctrl+A to select all · Ctrl+C to copy · Esc to close"));
                    (name.clone(), source.render(name))
                }
            };
            panel = panel.child(actions).child(content).capture_key_down(
                cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                    let m = &e.keystroke.modifiers;
                    if e.keystroke.key == "escape" && !m.control && !m.alt && !m.shift && !m.platform {
                        v.close_message_reader(&target, w, cx);
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            );
            return (name, panel.into_any_element(), None);
        }
        if self.saved.sidebar.active.as_ref() == Some(&target.owner) {
            for (formatted, key, label) in [
                (true, "format", "Read complete formatted reply"),
                (false, "select-all", "Select text in complete message"),
            ] {
                if !can_expand(message, formatted) { continue; }
                let expand = target.clone();
                actions = actions.child(Button::new(SharedString::from(format!("ordinary.reader.{}.{key}", message.id))).ghost().compact()
                    .label(label)
                    .on_activate(busy, cx.listener(move |v, _, w, cx| {
                        v.open_complete_message(expand.clone(), formatted, w, cx)
                    })));
            }
        }
        if chart::candidate(message) {
            let destination = target.clone();
            actions = actions.child(Button::new(SharedString::from(format!("ordinary.reader.{}.chart", message.id))).ghost().compact()
                .icon(ShellIcon::ChartColumn).tooltip("Chart table…").accessibility_label("Chart table…")
                .on_activate(busy, cx.listener(move |v, _, w, cx| {
                    v.open_message_chart(destination.clone(), w, cx)
                })));
        }
        if !body.is_empty() {
            let label = if multiple { "Select text in this part" } else { "Select message text" };
            actions = actions.child(Button::new(SharedString::from(format!("ordinary.reader.{}.select", message.id))).ghost().compact()
                .icon(ShellIcon::ScanText).tooltip(label).accessibility_label(label)
                .on_activate(busy, cx.listener(move |v, _, w, cx| v.select_saved_text(target.clone(), w, cx))));
        }
        let body = message_body::render(message, body, None, cx);
        if message.role == "system" {
            return (label, panel.child(system_surface(body, actions, cx)).into_any_element(), None);
        }
        let body = message_surface(message, body, cx);
        (label, panel.child(body).into_any_element(), Some(actions))
    }
}
