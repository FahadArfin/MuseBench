use gpui_kit::{
    AccessibleAction, AnyElement, App, Div, Edges, Entity, EntityId, InteractiveElement,
    IntoElement, ParentElement, Render, Role, Stateful, StatefulInteractiveElement, Styled, View,
    ViewElement, Window,
    accesskit::{ActionData, Node, NodeId, TextPosition, TextSelection},
    base::{
        ObservedElement, TestSupportExt,
        input::{InputAccessibility, InputEditorStyle},
    },
    component::{ActiveTheme, input::TextareaState, native_menu::NativeMenu},
    div, px, relative,
};
use std::{cell::RefCell, mem, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

// Match the complete-body byte ceiling. Bound the synthetic tree separately
// so a transcript full of empty lines doesn't allocate a node per byte.
const MAX_BYTES: usize = 1024 * 1024;
const MAX_RUNS: usize = 4096;

struct TextRun {
    node: Node,
    offsets: Vec<usize>,
}

impl TextRun {
    fn new(start: usize, text: &str, words: Vec<u8>) -> Self {
        let mut node = Node::new(Role::TextRun);
        node.set_value(text);
        let mut offsets = vec![start];
        let mut chars = text.chars().peekable();
        let mut lengths = Vec::new();
        let mut offset = start;
        while let Some(ch) = chars.next() {
            let mut len = ch.len_utf8();
            // Match the actual input's cursor boundaries. CRLF is one
            // position; other characters are Unicode scalar values.
            if ch == '\r' && chars.next_if_eq(&'\n').is_some() {
                len += 1;
            }
            lengths.push(len as u8);
            offset += len;
            offsets.push(offset);
        }
        node.set_character_lengths(lengths);
        node.set_word_starts(words);
        Self { node, offsets }
    }
}

pub(crate) struct TextRuns(Vec<TextRun>);

impl TextRuns {
    pub(crate) fn nodes(&self) -> impl Iterator<Item = &Node> { self.0.iter().map(|run| &run.node) }
    pub(crate) fn new(text: &str) -> Option<Self> {
        if text.len() > MAX_BYTES {
            return None;
        }
        let lines = 1 + text.bytes().filter(|&b| b == b'\n').take(MAX_RUNS).count();
        let mut spare = MAX_RUNS.checked_sub(lines)?;
        let mut runs = Vec::new();
        let mut start = 0;
        for line in text.split_inclusive('\n') {
            let mut from = 0;
            let mut characters = 0usize;
            let mut words = Vec::new();
            // AccessKit compares *cursor positions* as u8 as well as word
            // starts. A long single token must also span linked runs. Keep
            // room for the final line break and never mark a continuation
            // as a new word just because it starts a synthetic child.
            let body = line.strip_suffix('\n')
                .map_or(line, |s| s.strip_suffix('\r').unwrap_or(s));
            'segments: for (at, segment) in body.split_word_bound_indices() {
                for (within, _) in segment.char_indices() {
                    if characters == 254 {
                        if spare == 0 {
                            // Keep all text and byte mappings. Suppress word
                            // metadata rather than alias positions in a run.
                            words.clear();
                            break 'segments;
                        }
                        let split = at + within;
                        runs.push(TextRun::new(start + from, &line[from..split], mem::take(&mut words)));
                        spare -= 1;
                        from = split;
                        characters = 0;
                    }
                    if within == 0 && !segment.trim_start().is_empty() {
                        words.push(characters as u8);
                    }
                    characters += 1;
                }
            }
            runs.push(TextRun::new(start + from, &line[from..], words));
            start += line.len();
        }
        if text.is_empty() || text.ends_with('\n') {
            runs.push(TextRun::new(start, "", Vec::new()));
        }
        Some(Self(runs))
    }

    pub(crate) fn linked_node(&self, ids: &[NodeId], index: usize) -> Node {
        let mut node = self.0[index].node.clone();
        if index > 0 && !self.0[index - 1].node.value().unwrap_or("").ends_with('\n') {
            node.set_previous_on_line(ids[index - 1]);
        }
        if index + 1 < self.0.len() && !node.value().unwrap_or("").ends_with('\n') {
            node.set_next_on_line(ids[index + 1]);
        }
        node
    }

    pub(crate) fn position(&self, ids: &[NodeId], offset: usize) -> Option<TextPosition> {
        let index = self
            .0
            .partition_point(|run| run.offsets[0] <= offset)
            .checked_sub(1)?;
        let character_index = self.0[index].offsets.binary_search(&offset).ok()?;
        Some(TextPosition {
            node: *ids.get(index)?,
            character_index,
        })
    }

    pub(crate) fn offset(&self, ids: &[NodeId], position: TextPosition) -> Option<usize> {
        let index = ids.iter().position(|&id| id == position.node)?;
        self.0
            .get(index)?
            .offsets
            .get(position.character_index)
            .copied()
    }
}

type CurrentField = Rc<dyn Fn(EntityId, &App) -> bool>;

pub(crate) struct SourceReader {
    state: Entity<TextareaState>,
    runs: Option<Rc<TextRuns>>,
    current: CurrentField,
}

impl SourceReader {
    pub(crate) fn new(
        state: Entity<TextareaState>,
        text: &str,
        current: impl Fn(EntityId, &App) -> bool + 'static,
    ) -> Self {
        Self {
            state,
            runs: TextRuns::new(text).map(Rc::new),
            current: Rc::new(current),
        }
    }

    pub(crate) fn owns(&self, entity: EntityId) -> bool {
        self.state.entity_id() == entity
    }

    pub(crate) fn field(&self) -> &Entity<TextareaState> {
        &self.state
    }

    pub(crate) fn render(&self, label: String) -> AnyElement {
        self.view(label, None)
    }

    pub(crate) fn document(&self, zoom: u32) -> AnyElement {
        self.view("Read-only document source".to_owned(), Some(zoom))
    }

    fn view(&self, label: String, document_zoom: Option<u32>) -> AnyElement {
        ViewElement::new(TranscriptText {
            state: self.state.clone(),
            current: self.current.clone(),
            runs: self.runs.clone(),
            label,
            document_zoom,
        })
        .into_any_element()
    }
}

struct TranscriptText {
    state: Entity<TextareaState>,
    current: CurrentField,
    runs: Option<Rc<TextRuns>>,
    label: String,
    document_zoom: Option<u32>,
}

// Use the native field's view identity and focus. gpui-base 0.9.0 returns
// this root from InputBaseState::render in both production and test builds.
// The styled facade doesn't give callers access to that root.
type NativeTextarea = ObservedElement<Stateful<Div>>;

impl View for TranscriptText {
    fn entity_id(&self) -> Option<EntityId> {
        Some(self.state.entity_id())
    }

    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let editor_style = InputEditorStyle {
            foreground: theme.foreground,
            muted_foreground: theme.muted_foreground,
            selection: theme.selection,
            caret: theme.caret,
            ..InputEditorStyle::default()
        };
        let mut element = self.state.update(cx, |state, cx| {
            state.set_accessibility(
                InputAccessibility::new(Some(Role::MultilineTextInput))
                    .with_label(Some(self.label.into()))
                    .with_value_exposed(true)
                    .with_accessibility_id(
                        self.document_zoom
                            .map(|_| "ordinary.document.source-field".into()),
                    ),
            );
            state.set_editor_paddings(Edges {
                top: px(5.),
                bottom: px(5.),
                left: px(9.),
                right: px(9.),
            });
            state.set_editor_style(editor_style);
            state.on_context_menu(Rc::new(|_, capabilities, position, window, cx| {
                NativeMenu::new()
                    .menu_with_disabled(
                        "Copy",
                        !capabilities.is_copyable(),
                        Box::new(gpui_kit::base::input::Copy),
                    )
                    .menu("Select All", Box::new(gpui_kit::base::input::SelectAll))
                    .show(position, window, cx);
            }));
            Render::render(state, window, cx).into_any_element()
        });

        if window.is_a11y_active() {
            if let Some(native) = element.downcast_mut::<NativeTextarea>() {
                let native = mem::replace(native, div().id("unused").test_support());
                element = if let Some(runs) = self.runs {
                    decorate(native, &self.state, self.current, runs, cx)
                } else {
                    native.a11y_synthetic_children(|builder| builder.parent_node().set_read_only())
                }
                .into_any_element();
            }
        }

        let focused = self.state.read(cx).has_selection_focus(window, cx);
        let theme = cx.theme();
        if let Some(zoom) = self.document_zoom {
            return div()
                .w_full()
                .font_family("Consolas")
                .text_size(px(16. * zoom as f32 / 100.))
                .child(element);
        }
        div()
            .flex()
            .w_full()
            .min_w_0()
            .rounded(theme.radius)
            .border_1()
            .border_color(if focused { theme.ring } else { theme.border })
            .bg(theme.background)
            .text_sm()
            .line_height(relative(1.4))
            .child(element)
    }
}

fn decorate(
    native: NativeTextarea,
    field: &Entity<TextareaState>,
    current: CurrentField,
    runs: Rc<TextRuns>,
    cx: &App,
) -> NativeTextarea {
    let input = field.read(cx);
    let range = input.selected_range();
    let (anchor, focus) = if input.is_selection_reversed() {
        (range.end, range.start)
    } else {
        (range.start, range.end)
    };
    let field = field.downgrade();
    let ids = Rc::new(RefCell::new(Vec::new()));
    let action_ids = ids.clone();
    let action_runs = runs.clone();

    native
        .a11y_synthetic_children(move |builder| {
            builder.parent_node().set_read_only();
            let run_ids: Vec<_> = (0..runs.0.len())
                .map(|index| builder.synthetic_node_id(index))
                .collect();
            for (index, id) in run_ids.iter().enumerate() {
                let node = runs.linked_node(&run_ids, index);
                if !builder.push_child(*id, node) {
                    return;
                }
            }
            if let (Some(anchor), Some(focus)) = (
                runs.position(&run_ids, anchor),
                runs.position(&run_ids, focus),
            ) {
                builder
                    .parent_node()
                    .set_text_selection(TextSelection { anchor, focus });
            }
            *ids.borrow_mut() = run_ids;
        })
        .on_a11y_action(
            AccessibleAction::SetTextSelection,
            move |data, window, cx: &mut App| {
                let (Some(ActionData::SetTextSelection(selection)), Some(field)) =
                    (data, field.upgrade())
                else {
                    return;
                };
                if !current(field.entity_id(), cx) {
                    return;
                }
                let ids = action_ids.borrow();
                let (Some(anchor), Some(focus)) = (
                    action_runs.offset(&ids, selection.anchor),
                    action_runs.offset(&ids, selection.focus),
                ) else {
                    return;
                };
                field.update(cx, |input, cx| {
                    if input.presentation().is_readonly() {
                        input.focus(window, cx);
                        input.set_selected_range_with_direction(
                            anchor.min(focus)..anchor.max(focus),
                            anchor > focus,
                            cx,
                        );
                        window.notify_text_selection_changed(input.presentation().focus_handle());
                    }
                });
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{AppContext, Element, TestAppContext, WindowOptions};

    #[gpui_kit::test]
    fn projection_uses_the_pinned_native_textarea_root(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (handle, field) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut state = TextareaState::new(window, cx);
                    state.set_value("native", window, cx);
                    state.set_readonly(true, cx);
                    state
                })
            })
            .unwrap()
        });
        cx.update_window(handle, |_, window, cx| {
            field.update(cx, |state, cx| {
                state.set_accessibility(InputAccessibility::new(Some(Role::MultilineTextInput)));
                let mut element = Render::render(state, window, cx).into_any_element();
                let native = element.downcast_mut::<NativeTextarea>().unwrap();
                assert_eq!(native.a11y_role(), Some(Role::MultilineTextInput));
            });
        })
        .unwrap();
    }

    #[test]
    fn range_offsets_preserve_unicode_word_starts_across_long_lines() {
        let prefix = "  café e\u{301} 🧭 ";
        let text = format!("{prefix}{} tail\r\nnext", "x".repeat(300));
        let runs = TextRuns::new(&text).unwrap();
        assert_eq!(runs.0.len(), 3);
        assert_eq!(runs.0[0].node.word_starts(), &[2, 7, 10, 12]);
        assert!(runs.0[1].node.value().unwrap().ends_with("tail\r\n"));
        assert_eq!(runs.0[1].node.word_starts(), &[59]);
        let ids = [NodeId(70), NodeId(71), NodeId(72)];
        let boundary = text.find("tail").unwrap();
        let position = runs.position(&ids, boundary).unwrap();
        assert_eq!(position.node, ids[1]);
        assert_eq!(runs.offset(&ids, position), Some(boundary));
        assert_eq!(runs.linked_node(&ids, 0).next_on_line(), Some(ids[1]));
        assert_eq!(runs.linked_node(&ids, 1).previous_on_line(), Some(ids[0]));
        assert_eq!(runs.linked_node(&ids, 1).next_on_line(), None);
        let single = TextRuns::new(&"x".repeat(12000)).unwrap();
        assert!(single.nodes().all(|node| node.character_lengths().len() <= 255));
        assert!(single.nodes().skip(1).all(|node| node.word_starts().is_empty()));
        let dense = format!("{}{}", text, "\n".repeat(MAX_RUNS - 2));
        let bounded = TextRuns::new(&dense).unwrap();
        assert_eq!(bounded.0.len(), MAX_RUNS);
        assert_eq!(bounded.nodes().map(|node| node.value().unwrap()).collect::<String>(), dense);
    }

    #[test]
    fn range_offsets_preserve_unicode_crlf_and_final_empty_line() {
        let text = "First\r\n日本語 café e\u{301} 🧭\n";
        let runs = TextRuns::new(text).unwrap();
        let ids = [NodeId(100), NodeId(101), NodeId(102)];
        assert_eq!(runs.0[0].node.character_lengths(), &[1, 1, 1, 1, 1, 2]);
        assert_eq!(
            runs.0
                .iter()
                .map(|run| run.node.value().unwrap())
                .collect::<String>(),
            text
        );
        for offset in
            (0..=text.len()).filter(|&offset| text.is_char_boundary(offset) && offset != 6)
        {
            assert_eq!(
                runs.offset(&ids, runs.position(&ids, offset).unwrap()),
                Some(offset)
            );
        }
        assert!(runs.position(&ids, 6).is_none());
        assert_eq!(runs.position(&ids, text.len()).unwrap().node, ids[2]);
        assert!(
            runs.offset(
                &ids,
                TextPosition {
                    node: NodeId(23),
                    character_index: 0
                }
            )
            .is_none()
        );
        assert!(
            runs.offset(
                &ids,
                TextPosition {
                    node: ids[0],
                    character_index: 8
                }
            )
            .is_none()
        );
        assert!(TextRuns::new(&"\n".repeat(MAX_RUNS)).is_none());
    }
}
