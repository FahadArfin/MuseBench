use super::*;
use crate::chat::{message_content, SelectionCopy};
use gpui_kit::component::text::TextViewState;
use std::{cell::RefCell, rc::Rc};

use crate::ordinary_message_text::SourceReader;

// At most one stored body is parsed, only after the user requests it.
const MAX_FORMATTED_BYTES: usize = 64 * 1024;

pub(super) struct FormattedMessage {
    message_id: String,
    body_ref: String,
    revision: String,
    selection: String,
    content: ReaderContent,
}

enum ReaderContent {
    Markdown {
        state: Entity<TextViewState>,
        copy: Rc<RefCell<SelectionCopy>>,
    },
    Source(SourceReader),
}

fn source_text_field(
    text: &str,
    window: &mut Window,
    cx: &mut Context<TextareaState>,
) -> TextareaState {
    let mut field = TextareaState::new(window, cx).auto_grow(3, 10);
    field.set_value(text.to_owned(), window, cx);
    field.set_readonly(true, cx);
    field
}

impl OrdinaryCodeView {
    fn can_read_message(&self, body_ref: &str) -> bool {
        !self.stale
            && !self.actor_stopped
            && !self.closing
            && self.body_complete.contains(body_ref)
            && !self.body_truncated.contains(body_ref)
            && self.body_revisions.contains_key(body_ref)
            && self
                .bodies
                .get(body_ref)
                .is_some_and(|text| !text.is_empty())
    }

    fn reader_is_current(&self, reader: &FormattedMessage) -> bool {
        self.can_read_message(&reader.body_ref)
            && self.body_revisions.get(&reader.body_ref) == Some(&reader.revision)
            && self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.selection == reader.selection)
            && self.history.iter().any(|message| {
                message.id == reader.message_id && message.body_ref == reader.body_ref
            })
    }

    pub(super) fn discard_stale_format(&mut self) {
        if self
            .formatted_message
            .as_ref()
            .is_some_and(|reader| !self.reader_is_current(reader))
        {
            self.formatted_message = None;
        }
    }

    fn open_message_reader(
        &mut self,
        id: &str,
        reference: &str,
        source: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_read_message(reference)
            || !self
                .history
                .iter()
                .any(|m| m.id == id && m.body_ref == reference)
        {
            return;
        }
        let (Some(snapshot), Some(text), Some(revision)) = (
            &self.snapshot,
            self.bodies.get(reference),
            self.body_revisions.get(reference),
        ) else {
            return;
        };
        let content = if source {
            let state = cx.new(|cx| source_text_field(text, window, cx));
            if state.read(cx).value().as_ref() != text.as_str() {
                self.status =
                    "The selection view could not preserve the complete message text.".into();
                cx.notify();
                return;
            }
            state.update(cx, |input, cx| input.focus(window, cx));
            let owner = cx.weak_entity();
            ReaderContent::Source(SourceReader::new(state, text, move |field, cx| {
                owner.upgrade().is_some_and(|view| view.read(cx).source_reader_is_current(field))
            }))
        } else {
            if text.len() > MAX_FORMATTED_BYTES {
                return;
            }
            let state = cx.new(|cx| {
                TextViewState::markdown(text, cx)
                    .selectable(true)
                    .scrollable(false)
            });
            ReaderContent::Markdown {
                state,
                copy: Rc::default(),
            }
        };
        self.formatted_message = Some(FormattedMessage {
            message_id: id.to_owned(),
            body_ref: reference.to_owned(),
            revision: revision.clone(),
            selection: snapshot.selection.clone(),
            content,
        });
        cx.notify();
    }

    pub(super) fn format_button(
        &self,
        message: &MessagePreview,
        number: u64,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.can_read_message(&message.body_ref) {
            return None;
        }
        let current = self.formatted_message.as_ref().filter(|reader| {
            reader.message_id == message.id && reader.body_ref == message.body_ref
        });
        let mut actions = div().flex().flex_wrap().gap_1();
        for source in [false, true] {
            if !source && self.bodies.get(&message.body_ref)?.len() > MAX_FORMATTED_BYTES {
                continue;
            }
            let active = current
                .is_some_and(|reader| matches!(reader.content, ReaderContent::Source(_)) == source);
            let (key, label) = match (source, active) {
                (true, true) => ("select-text", "Close text selection"),
                (true, false) => ("select-text", "Select message text"),
                (false, true) => ("format", "Show plain text"),
                (false, false) => ("format", "Show formatted message"),
            };
            let (id, reference) = (message.id.clone(), message.body_ref.clone());
            actions = actions.child(
                Button::new(SharedString::from(format!("ordinary.message.{key}.{id}")))
                    .label(label)
                    .accessibility_label(format!("{label} for loaded message {number}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if active {
                            this.formatted_message = None;
                            cx.notify();
                        } else {
                            this.open_message_reader(&id, &reference, source, window, cx);
                        }
                    })),
            );
        }
        Some(actions)
    }

    pub(super) fn formatted_content(
        &self,
        message: &MessagePreview,
        text: &str,
        number: u64,
    ) -> Option<AnyElement> {
        let formatted = self.formatted_message.as_ref()?;
        if formatted.message_id != message.id || formatted.body_ref != message.body_ref {
            return None;
        }
        let role = accessible_message_role(&message.role);
        Some(match &formatted.content {
            ReaderContent::Source(reader) => reader.render(format!(
                "Selectable text for loaded message {number}, {role}"
            )),
            // The rich renderer disables link activation and image fetching.
            ReaderContent::Markdown { state, copy } => message_content(
                state.clone(),
                text.to_owned(),
                format!("ordinary.formatted.{}", message.id),
                format!("Formatted message {number}, {role}"),
                copy.clone(),
            ),
        })
    }

    fn source_reader_is_current(&self, field: EntityId) -> bool {
        self.formatted_message.as_ref().is_some_and(|reader| {
            matches!(&reader.content, ReaderContent::Source(source) if source.owns(field))
                && self.reader_is_current(reader)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::source_text_field;
    use gpui_kit::{AppContext, EntityInputHandler, TestAppContext, WindowOptions};

    #[gpui_kit::test]
    fn source_reader_selects_original_unicode_and_refuses_edits(cx: &mut TestAppContext) {
        const TEXT: &str = "Before\r\n日本語 🧭\n**literal Markdown**";
        cx.update(gpui_kit::init);
        let (handle, field) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| source_text_field(TEXT, window, cx))
            })
            .unwrap()
        });
        cx.update_window(handle, |_, window, cx| {
            field.update(cx, |input, cx| {
                input.select_all(window, cx);
                assert_eq!(input.selected_text().to_string(), TEXT);
                input.replace_text_in_range(None, "replace", window, cx);
                assert_eq!(input.value().as_ref(), TEXT);
            });
        })
        .unwrap();
    }
}
