//! Native rich-text drafting for Work document paragraphs, headings and list items.
//! Keep the editable textarea intact while the independent styled preview updates.
use super::*;
use gpui_kit::component::{Selectable, input::{Textarea, TextareaState}};
use musebench_core::work::creative_edit::controls::document::fields::{Mark, rich::{Draft, Kind, ListAction}};
use musebench_platform::ordinary_profile::WorkSaveError;
use musebench_core::work::blocks::colors::ColorField;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
#[path = "ordinary_startup_work_rich_recovery.rs"]
mod recovery;
#[path = "ordinary_startup_work_rich_history.rs"]
mod history;
use history::{History, Snapshot};
use recovery::{Choice, Recovery};

fn rich_preview_highlight(marks: [bool; 5]) -> HighlightStyle {
    HighlightStyle {
        font_weight: marks[0].then_some(FontWeight::BOLD),
        font_style: marks[1].then_some(FontStyle::Italic),
        underline: marks[2].then_some(UnderlineStyle { thickness: px(1.), ..Default::default() }),
        strikethrough: marks[4].then_some(StrikethroughStyle { thickness: px(1.), color: None }),
        ..Default::default()
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn rich_preview_strike_is_independent_of_other_marks() {
    assert!(Mark::ALL.contains(&Mark::Strike));
    assert!(rich_preview_highlight([false, false, false, false, true]).strikethrough.is_some());
    assert!(rich_preview_highlight([true, true, true, true, false]).strikethrough.is_none());
}

fn grapheme_split_allowed(text: &str, caret: usize) -> bool {
    caret == text.len() || text.grapheme_indices(true).any(|(offset, _)| offset == caret)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn split_requires_grapheme_boundary_for_combining_text_and_emoji() {
    let combining = "e\u{301}x";
    assert!(!grapheme_split_allowed(combining, 1));
    assert!(grapheme_split_allowed(combining, "e\u{301}".len()));
    let emoji = "👩\u{200d}💻x";
    assert!(!grapheme_split_allowed(emoji, "👩".len()));
    assert!(!grapheme_split_allowed(emoji, "👩\u{200d}".len()));
    assert!(grapheme_split_allowed(emoji, "👩\u{200d}💻".len()));
    assert!(grapheme_split_allowed(emoji, 0));
    assert!(grapheme_split_allowed(emoji, emoji.len()));
    assert!(!grapheme_split_allowed(emoji, emoji.len() + 1));
}

pub(in super::super) struct TextEditor {
    item: String,
    revision: u64,
    draft: Draft,
    history: History,
    text: Entity<TextareaState>,
    label: Entity<TextareaState>,
    url: Entity<TextareaState>,
    item_number: Entity<InputState>,
    foreground_color: Entity<InputState>,
    shading_color: Entity<InputState>,
    problem: Option<String>,
    recovery: Recovery,
    _changes: Vec<Subscription>,
}

#[derive(Clone, Copy)]
enum Command {
    Recovery(Choice),
    History(bool),
    Mark(Option<Mark>),
    Color(ColorField, Option<u32>),
    CustomColor(ColorField),
    Tab(bool),
    Kind(Kind),
    Item(usize),
    Jump,
    List(ListAction),
    UseSelection,
    ClearSource,
    CopySource,
    CopyText,
    Discard,
    SplitParagraph,
    Save,
}

pub(super) fn input(
    value: &str,
    rows: usize,
    hint: &'static str,
    window: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) -> Option<Entity<TextareaState>> {
    let field = cx.new(|cx| {
        let mut field = TextareaState::new(window, cx).auto_grow(rows, 12).placeholder(hint);
        field.set_value(value.to_owned(), window, cx);
        field
    });
    (field.read(cx).value().as_ref() == value).then_some(field)
}

pub(super) fn open_button(id: &str, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Button {
    let id = id.to_owned();
    Button::new("work.document.rich.open").label("Edit and format text").on_activate(
        busy, cx.listener(move |view, _, window, cx| {
            let work = &mut view.work;
            if work.busy || work.fenced || work.has_unsaved() { return; }
            let Some((item, revision, read)) = &work.selected else { return };
            let Some(panel) = work.objects.as_mut().filter(|p| p.selected_block() == Some(id.as_str())) else {
                return;
            };
            let Some(draft) = read.controls.document.as_ref()
                .and_then(|d| d.blocks.iter().find(|b| b.id == id))
                .and_then(|b| Draft::open(&b.fields)) else { return };
            let (label, url) = draft.source();
            let (Some(text), Some(label), Some(url)) = (
                input(&draft.text(), 3, "Write text", window, cx),
                input(label, 1, "Source label", window, cx),
                input(url, 1, "https://", window, cx),
            ) else {
                work.notice = Some("This block contains text the native editor cannot preserve. Edit individual fields instead.".into());
                cx.notify();
                return;
            };
            let changes = [&text, &label, &url].into_iter().map(|input| cx.subscribe_in(input, window, |view, field, event, window, cx| {
                if !matches!(event, InputEvent::Change) { return; }
                let busy = view.work.busy;
                let Some(Editor::Text(editor)) = view.work.objects.as_mut().and_then(|p| p.rich.as_mut()) else { return };
                if ![&editor.text, &editor.label, &editor.url].iter().any(|f| f.entity_id() == field.entity_id())
                    || !editor.recovery.editing() { return; }
                if !busy && !editor.composing(window, cx) {
                    editor.problem = editor.sync(cx).err().map(str::to_owned);
                }
                editor.schedule_recovery(window, cx);
                cx.notify();
            })).collect();
            let field = text.entity_id();
            let item_number = cx.new(|cx| InputState::new(window, cx).placeholder("Item number")
                .validate(|s, _| s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit())));
            let foreground_color = cx.new(|cx| InputState::new(window, cx).placeholder("RRGGBB"));
            let shading_color = cx.new(|cx| InputState::new(window, cx).placeholder("RRGGBB"));
            panel.rich = Some(Editor::Text(Box::new(TextEditor {
                item: item.clone(), revision: *revision, draft, history: History::default(), text, label, url,
                item_number, foreground_color, shading_color, problem: None, recovery: Recovery::default(), _changes: changes,
            })));
            work.notice = None;
            TextEditor::dispatch(view, Command::Recovery(Choice::Check), field, window, cx);
            cx.notify();
        }),
    )
}

impl WorkBrowse {
    pub(in super::super::super::super) fn rich_editor_visible(&self) -> bool {
        matches!(self.objects.as_ref().and_then(|panel| panel.rich.as_ref()), Some(Editor::Text(_)))
    }
    pub(in super::super::super::super) fn rich_text_focused(&self, window: &Window, cx: &App) -> bool {
        matches!(self.objects.as_ref().and_then(|panel| panel.rich.as_ref()),
            Some(Editor::Text(editor)) if editor.text.read(cx).focus_handle(cx).is_focused(window))
    }
}

impl TextEditor {
    fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        [&self.item_number, &self.foreground_color, &self.shading_color].into_iter().any(|field| {
            field.update(cx, |field, cx| field.marked_text_range(window, cx).is_some())
        }) ||
        [&self.text, &self.label, &self.url].into_iter().any(|field| {
            field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
        })
    }

    fn sync(&mut self, cx: &App) -> Result<Range<usize>, &'static str> {
        let field = self.text.read(cx);
        let selection = field.selected_range();
        let text = field.value();
        if text.get(selection.clone()).is_none() { return Err("Finish selecting text before editing."); }
        let old = self.draft.text();
        if old != text.as_ref() {
            let mut caret = old.len().min(selection.end);
            while !old.is_char_boundary(caret) { caret -= 1; }
            let before = Snapshot { draft: self.draft.clone(), selection: caret..caret, reversed: false };
            self.draft.input(text.as_ref(), selection.end)?;
            self.history.record(before);
        }
        Ok(selection)
    }

    fn modify(
        &mut self, command: Command, window: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<(), &'static str> {
        let selection = self.sync(cx)?;
        let reversed = self.text.read(cx).is_selection_reversed();
        let snapshot = || Snapshot { draft: self.draft.clone(), selection: selection.clone(), reversed };
        if let Command::History(redo) = command {
            let Some(target) = self.history.step(redo, snapshot()) else { return Ok(()); };
            let value = target.draft.text();
            self.text.update(cx, |field, cx| {
                field.set_value(value, window, cx);
                field.focus(window, cx);
                field.set_selected_range_with_direction(target.selection, target.reversed, cx);
            });
            self.draft = target.draft;
            return Ok(());
        }
        let before = matches!(command, Command::Mark(_) | Command::Color(_, _) | Command::CustomColor(_)
            | Command::Kind(_) | Command::Tab(_) | Command::List(_)).then(snapshot);
        match command {
            Command::Mark(_) | Command::Color(_, _) | Command::CustomColor(_) => {
                match command {
                    Command::Mark(mark) => self.draft.format(selection.clone(), mark)?,
                    Command::Color(field, color) => self.draft.set_color(selection.clone(), field, color)?,
                    Command::CustomColor(field) => {
                        let input = match field {
                            ColorField::Foreground => &self.foreground_color,
                            ColorField::Shading => &self.shading_color,
                            _ => return Err("Custom color is unavailable for this field."),
                        };
                        let value = input.read(cx).value();
                        let value = value.trim().strip_prefix('#').unwrap_or(value.trim());
                        if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
                            input.update(cx, |field, cx| field.focus(window, cx));
                            return Err("Enter a six-digit RGB color, for example 1756AB or #1756AB.");
                        }
                        let color = u32::from_str_radix(value, 16)
                            .map_err(|_| "Enter a six-digit RGB color.")?;
                        self.draft.set_color(selection.clone(), field, Some(color))?;
                    },
                    _ => unreachable!(),
                }
                self.text.update(cx, |field, cx| {
                    field.focus(window, cx);
                    if matches!(command, Command::CustomColor(_)) {
                        field.set_selected_range_with_direction(selection, reversed, cx);
                    } else {
                        field.set_selected_range(selection, cx);
                    }
                });
            }
            Command::UseSelection => {
                if selection.is_empty() { return Err("Select text to use as the source label."); }
                let label = self.text.read(cx).selected_text().to_string();
                if label.encode_utf16().count() > 1000 { return Err("Select up to 1,000 characters."); }
                self.label.update(cx, |field, cx| field.set_value(label, window, cx));
                self.url.update(cx, |field, cx| field.focus(window, cx));
            }
            Command::ClearSource => {
                self.label.update(cx, |field, cx| field.set_value("", window, cx));
                self.url.update(cx, |field, cx| field.set_value("", window, cx));
            }
            Command::Kind(_) | Command::Item(_) | Command::Jump | Command::List(_) | Command::Tab(_) => {
                let mut next = self.draft.clone();
                let caret = match command {
                    Command::Kind(kind) => { next.set_kind(kind)?; selection.end }
                    Command::List(action) => {
                        if action == ListAction::Split && !grapheme_split_allowed(&next.text(), selection.start) {
                            return Err("Place the caret between complete characters before splitting.");
                        }
                        next.list(action, selection.start)?
                    },
                    Command::Item(index) => { next.choose(index)?; 0 }
                    Command::Jump => {
                        let index = self.item_number.read(cx).value().parse::<usize>().ok()
                            .and_then(|n| n.checked_sub(1)).ok_or("Enter a list item number.")?;
                        next.choose(index)?;
                        0
                    }
                    Command::Tab(remove) => {
                        next.tab(remove)?;
                        if remove { selection.end.saturating_sub(1) } else { selection.end + 1 }
                    }
                    _ => unreachable!(),
                };
                let value = next.text();
                let caret = if value.is_char_boundary(caret) { caret } else { 0 };
                self.text.update(cx, |field, cx| {
                    field.set_value(value.clone(), window, cx);
                    field.focus(window, cx);
                    field.set_selected_range(caret..caret, cx);
                });
                if self.text.read(cx).value().as_ref() != value.as_str() {
                    self.text.update(cx, |field, cx| field.set_value(self.draft.text(), window, cx));
                    return Err("This item's text cannot be represented without changes.");
                }
                self.draft = next;
            }
            _ => {}
        }
        if let Some(before) = before { self.history.record(before); }
        Ok(())
    }

    fn dispatch(
        view: &mut OrdinaryStartupView, command: Command, field_id: EntityId,
        window: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    ) {
        let work = &mut view.work;
        if work.busy || work.edit.is_some() { return; }
        let Some(panel) = &mut work.objects else { return };
        let Some(Editor::Text(editor)) = &mut panel.rich else { return };
        if editor.text.entity_id() != field_id || editor.composing(window, cx) { return; }
        if let Command::Recovery(choice) = command {
            Self::recovery_action(view, choice, window, cx);
            return;
        }
        if !editor.recovery.editing() { return; }
        if work.fenced && !matches!(command, Command::Discard | Command::CopyText | Command::CopySource) {
            return;
        }
        match command {
            Command::Discard => Self::recovery_action(view, Choice::Discard, window, cx),
            Command::CopyText | Command::CopySource => {
                let value = if matches!(command, Command::CopyText) {
                    editor.draft.plain_text(editor.text.read(cx).value().as_ref())
                } else { editor.url.read(cx).value().to_string() };
                cx.write_to_clipboard(ClipboardItem::new_string(value));
            }
            Command::Save | Command::SplitParagraph => {
                let Some((item, revision, doc)) = &work.selected else { return };
                if *item != editor.item || *revision != editor.revision || doc.kind != "document" { return; }
                let split = matches!(command, Command::SplitParagraph);
                let result = editor.sync(cx).and_then(|selection| {
                    let label = editor.label.read(cx).value();
                    let url = editor.url.read(cx).value();
                    if split {
                        if !selection.is_empty() {
                            return Err("Place the caret between characters without selecting text.");
                        }
                        if !grapheme_split_allowed(editor.text.read(cx).value().as_ref(), selection.start) {
                            return Err("Place the caret between complete characters before splitting.");
                        }
                        editor.draft.split_paragraph(selection.start, label.as_ref(), url.as_ref())
                    } else {
                        editor.draft.edit(label.as_ref(), url.as_ref())
                    }
                });
                let edit = match result {
                    Ok(edit) => edit,
                    Err(message) => { editor.problem = Some(message.into()); cx.notify(); return; }
                };
                let action = Action::Document(Change::Rich(edit));
                if !action.permitted(&doc.controls) { return; }
                let item = item.clone();
                let previous = *revision;
                let block = editor.draft.id().to_owned();
                let owner = work.owner.clone();
                let generation = work.generation;
                let package = view.saved.inputs.work_package();
                let recovery_draft = editor.draft.clone();
                let recovery_label = editor.label.read(cx).value().to_string();
                let recovery_url = editor.url.read(cx).value().to_string();
                let ticket = editor.recovery.stop();
                work.busy = true;
                work.notice = Some("Saving document text…".into());
                editor.problem = None;
                let job = cx.background_executor().spawn(async move {
                    let mut checkpointed = None;
                    let result = (|| {
                        let mut slot = owner.lock().map_err(|_| WorkSaveError::Unknown)?;
                        let library = slot.as_mut().ok_or(WorkSaveError::Rejected)?;
                        // Saving stops the timer, so the latest edit may not
                        // have reached its encrypted checkpoint. Persist the
                        // captured draft under the same owner before attempting
                        // the revision commit. Failed recovery never prevents
                        // the user's explicit save from proceeding.
                        checkpointed = ticket.as_ref().map(|session| {
                            session.lock().map_err(|_| "Local recovery could not be opened.").and_then(|mut session| {
                                session.checkpoint(library, &recovery_draft, &recovery_label, &recovery_url)
                            })
                        });
                        let saved = library.edit_reviewed_text(&package, &item, previous, &action)?;
                        let cleared = recovery::clear(&ticket, library).is_ok();
                        Ok::<_, WorkSaveError>((saved, cleared))
                    })();
                    (result, checkpointed)
                });
                cx.spawn_in(window, async move |view, cx| {
                    let (result, checkpointed) = job.await;
                    let _ = view.update_in(cx, |view, window, cx| {
                        let work = &mut view.work;
                        if work.generation != generation { return; }
                        work.busy = false;
                        match result {
                            Ok(((receipt, read), cleared)) => {
                                work.notice = Some(if split {
                                    format!("Split saved in revision {}. The new paragraph follows the original block.", receipt.revision)
                                } else {
                                    format!("Document text saved in revision {}.", receipt.revision)
                                });
                                if !cleared {
                                    work.notice = Some("Document saved. The older recovery copy could not be cleared. Review it next time you edit text.".into());
                                }
                                work.versions = None;
                                work.media_sources = None;
                                if let Some(panel) = &mut work.objects {
                                    panel.reset_selection();
                                    if read.as_ref().ok().and_then(|r| r.controls.document.as_ref())
                                        .is_some_and(|d| d.blocks.iter().any(|b| b.id == block))
                                    {
                                        panel.layer = Some(block);
                                    }
                                }
                                if let Ok(read) = read {
                                    work.selected = Some((receipt.item_id, receipt.revision, read));
                                } else {
                                    work.selected = None;
                                    work.request(Request::Library(None), cx);
                                }
                            }
                            Err(WorkSaveError::Unknown) => {
                                work.fenced = true;
                                work.notice = Some(match checkpointed {
                                    Some(Ok(true)) => "The save could not be confirmed. Copy the draft before reopening the workspace.".into(),
                                    Some(Ok(false)) => "The save could not be confirmed. No new recovery copy was needed for the unchanged text. Copy the draft before reopening the workspace.".into(),
                                    Some(Err(reason)) => format!("The save could not be confirmed. The latest encrypted recovery was also unconfirmed. {reason} Copy the draft before reopening the workspace."),
                                    None => "The save and the latest encrypted recovery could not be confirmed. Copy the draft before reopening the workspace.".into(),
                                });
                            }
                            Err(_) => {
                                let operation = if split { "Split" } else { "Save" };
                                work.notice = Some(match checkpointed {
                                    Some(Ok(true)) => "The draft was kept. Check the document size, page fit and saved revision before retrying.".into(),
                                    Some(Ok(false)) => format!("{operation} failed. The draft is still in the editor. No new encrypted recovery copy was needed for the unchanged text. Check the document size, page fit and saved revision before retrying."),
                                    Some(Err(reason)) => format!("{operation} failed. The draft is still in the editor. The latest changes could not be confirmed in encrypted recovery. {reason} Copy the text before closing if you cannot save it."),
                                    None => format!("{operation} failed. The draft is still in the editor. No encrypted recovery copy was confirmed for the latest changes. Copy the text before closing if you cannot save it."),
                                });
                                if let Some(Editor::Text(editor)) = work.objects.as_mut().and_then(|p| p.rich.as_mut()) {
                                    editor.recovery.status = match checkpointed {
                                        Some(Ok(true)) => "Save failed. The latest encrypted recovery copy is available.",
                                        Some(Ok(false)) => "No new encrypted recovery copy was needed for the unchanged text.",
                                        Some(Err(reason)) => reason,
                                        None => "No encrypted recovery copy was confirmed for the latest changes.",
                                    };
                                    if matches!(checkpointed, None | Some(Err(_))) {
                                        editor.schedule_recovery(window, cx);
                                    }
                                }
                            }
                        }
                        cx.notify();
                    });
                }).detach();
            }
            _ => {
                editor.problem = editor.modify(command, window, cx).err().map(str::to_owned);
                if editor.problem.is_none() { editor.schedule_recovery(window, cx); }
            }
        }
        cx.notify();
    }

    fn button(
        &self, id: impl Into<ElementId>, label: impl Into<SharedString>, command: Command,
        disabled: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Button {
        let field = self.text.entity_id();
        Button::new(id).label(label).on_activate(disabled,
            cx.listener(move |view, _, window, cx| Self::dispatch(view, command, field, window, cx)))
    }

    fn preview(&self, caret: usize) -> Div {
        let source = self.draft.text();
        let start = caret.min(source.len()).saturating_sub(2000).min(source.len().saturating_sub(5000));
        let mut start = start;
        while !source.is_char_boundary(start) { start -= 1; }
        let mut end = (start + 5000).min(source.len());
        while !source.is_char_boundary(end) { end -= 1; }
        let mut text = match self.draft.kind() {
            Kind::List(true) => format!("{}. ", self.draft.index() + 1),
            Kind::List(false) => "• ".to_owned(),
            _ => String::new(),
        };
        if start != 0 { text.push('…'); }
        let prefix = text.len();
        text.push_str(&source[start..end]);
        if end < source.len() { text.push('…'); }
        let spans = self.draft.spans().into_iter().filter_map(|span| {
            let left = span.bytes.start.max(start);
            let right = span.bytes.end.min(end);
            (left < right).then(|| (prefix + left - start..prefix + right - start, span.marks, span.colors))
        }).collect::<Vec<_>>();
        let styled = StyledText::new(text).with_highlights(spans.iter().map(|(bytes, marks, colors)| {
            let background = colors.background();
            let foreground = colors.foreground.or_else(|| background.map(|_| 0x172033));
            (bytes.clone(), HighlightStyle {
                color: foreground.map(|v| rgb(v).into()),
                background_color: background.map(|v| rgb(v).into()),
                ..rich_preview_highlight(*marks)
            })
        })).with_font_family_overrides(spans.iter().filter(|(_, marks, _)| marks[3])
            .map(|(bytes, _, _)| (bytes.clone(), SharedString::from("Consolas"))));
        let mut body = div().flex().flex_col().gap_1().min_w_0()
            .child(div().text_sm().child(if start > 0 || end < source.len() {
                "Formatted preview near the caret"
            } else { "Formatted preview" }));
        if let Kind::Heading(level) = self.draft.kind() {
            body = body.text_size(px((28. - f32::from(level) * 2.) * 4. / 3.));
        }
        body.child(styled)
    }

    pub(super) fn render(&self, busy: bool, fenced: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let blocked = busy || fenced;
        let row = || div().flex().items_center().gap_2().flex_wrap();
        let mut body = self.recovery_controls(busy, fenced, cx);
        if !self.recovery.editing() { return body; }
        let kind = self.draft.kind();
        let mut type_tools = row()
            .child(self.button("work.document.rich.undo", "Undo", Command::History(false), blocked || !self.history.available(false), cx))
            .child(self.button("work.document.rich.redo", "Redo", Command::History(true), blocked || !self.history.available(true), cx));
        for (index, (label, choice)) in [
            ("Paragraph", Kind::Paragraph), ("Bullets", Kind::List(false)), ("Numbering", Kind::List(true)),
        ].into_iter().enumerate() {
            type_tools = type_tools.child(self.button(("work.document.rich.type", index), label,
                Command::Kind(choice), blocked || kind == choice, cx).selected(kind == choice));
        }
        for n in 1..=6u8 {
            let choice = Kind::Heading(n);
            type_tools = type_tools.child(self.button(("work.document.rich.heading", n as usize),
                format!("H{n}"), Command::Kind(choice), blocked || kind == choice, cx)
                .selected(kind == choice).accessibility_label(format!("Heading level {n}")));
        }
        body = body.child(type_tools);
        if matches!(kind, Kind::List(_)) {
            use ListAction::*;
            let i = self.draft.index();
            let mut list = row().child(format!("Item {} of {}", i + 1, self.draft.count()))
                .child(self.button("work.document.rich.previous", "Previous item", Command::Item(i.saturating_sub(1)), blocked || i == 0, cx))
                .child(self.button("work.document.rich.next", "Next item", Command::Item(i + 1), blocked || i + 1 >= self.draft.count(), cx));
            if self.draft.count() > 4 {
                list = list.child(div().w(px(124.)).child(Input::new(&self.item_number)
                    .aria_label("List item number").disabled(blocked)))
                    .child(self.button("work.document.rich.jump", "Go to item", Command::Jump, blocked, cx));
            }
            for (index, (action, label)) in [
                (Insert, "Add item below"), (Split, "Split at caret"), (JoinPrevious, "Join previous"),
                (MoveUp, "Move up"), (MoveDown, "Move down"), (Duplicate, "Duplicate item"), (Delete, "Delete item"),
            ].into_iter().enumerate() {
                list = list.child(self.button(("work.document.rich.list", index), label,
                    Command::List(action), blocked || !self.draft.permits(action), cx));
            }
            body = body.child(list);
        }
        let selection = self.text.read(cx).selected_range();
        let marks = self.draft.marks(selection.clone());
        let mut tools = row();
        for mark in Mark::ALL {
            tools = tools.child(self.button(("work.document.rich.mark", mark as usize),
                mark.label(), Command::Mark(Some(mark)), blocked, cx).selected(marks[mark as usize]));
        }
        tools = tools
            .child(self.button("work.document.rich.clear", "Clear formatting", Command::Mark(None), blocked, cx))
            .child(self.button("work.document.rich.tab", "Add leading tab", Command::Tab(false), blocked, cx))
            .child(self.button("work.document.rich.untab", "Remove leading tab", Command::Tab(true), blocked, cx));
        let field = self.text.clone();
        let field_id = field.entity_id();
        let area = div().child(Textarea::new(&self.text).aria_label("Document block text").disabled(blocked))
            .capture_action(cx.listener(move |view, _: &gpui_kit::base::input::Undo, window, cx| {
                cx.stop_propagation();
                Self::dispatch(view, Command::History(false), field_id, window, cx);
            }))
            .capture_action(cx.listener(move |view, _: &gpui_kit::base::input::Redo, window, cx| {
                cx.stop_propagation();
                Self::dispatch(view, Command::History(true), field_id, window, cx);
            }))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if event.is_held || event.prefer_character_input || !key.modifiers.control
                    || crate::ordinary_startup_view::native_composition()
                    || key.modifiers.alt || key.modifiers.shift || !field.read(cx).focus_handle(cx).is_focused(window)
                { return; }
                let command = match key.key.as_str() {
                    "b" => Command::Mark(Some(Mark::Bold)),
                    "i" => Command::Mark(Some(Mark::Italic)),
                    "u" => Command::Mark(Some(Mark::Underline)),
                    "s" => Command::Save,
                    _ => return,
                };
                Self::dispatch(view, command, field.entity_id(), window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }));
        let mut colors = row();
        for (index, (label, field, value)) in [
            ("Blue text", ColorField::Foreground, Some(0x1756ab)),
            ("Red text", ColorField::Foreground, Some(0xb42318)),
            ("Default text", ColorField::Foreground, None),
            ("Yellow highlight", ColorField::Highlight, Some(0xffff00)),
            ("Green highlight", ColorField::Highlight, Some(0x00ff00)),
            ("No highlight", ColorField::Highlight, None),
            ("Blue shading", ColorField::Shading, Some(0xdbeafe)),
            ("No shading", ColorField::Shading, None),
        ].into_iter().enumerate() {
            colors = colors.child(self.button(("work.document.rich.color", index), label,
                Command::Color(field, value), blocked, cx));
        }
        let custom_colors = row()
            .child(div().child("Custom text RGB").child(div().w(px(124.))
                .child(Input::new(&self.foreground_color).aria_label("Custom text RGB color").disabled(blocked))))
            .child(self.button("work.document.rich.custom-foreground", "Apply text color",
                Command::CustomColor(ColorField::Foreground), blocked, cx))
            .child(div().child("Custom shading RGB").child(div().w(px(124.))
                .child(Input::new(&self.shading_color).aria_label("Custom shading RGB color").disabled(blocked))))
            .child(self.button("work.document.rich.custom-shading", "Apply shading",
                Command::CustomColor(ColorField::Shading), blocked, cx));
        body = body.child(tools).child(colors).child(custom_colors)
            .child(div().text_sm().child("Enter six hexadecimal digits (RRGGBB); # is optional. Applying a color returns focus to the text and restores the selection."))
            .child(div().text_sm().child("Select text to format it, or choose a style before typing. Ctrl+B, Ctrl+I, Ctrl+U · Ctrl+S to save"))
            .child(area).child(self.preview(selection.end));
        if matches!(kind, Kind::Paragraph | Kind::Heading(_)) {
            body = body.child(row().child(self.button(
                "work.document.rich.split-paragraph", "Split at caret and save",
                Command::SplitParagraph, blocked, cx,
            ))).child(div().text_sm().child(
                "Place the caret inside the text. The remainder becomes a new paragraph. Both blocks keep their formatting and source."
            ));
        }
        if let Some(message) = &self.problem {
            body = body.child(div().id("work.document.rich.status").role(Role::Status).child(message.clone()));
        }
        body.child(div().child("Block source"))
            .child(Textarea::new(&self.label).aria_label("Source label").disabled(blocked))
            .child(Textarea::new(&self.url).aria_label("Source URL").disabled(blocked))
            .child(row()
                .child(self.button("work.document.rich.selection-source", "Use selection as label", Command::UseSelection, blocked, cx))
                .child(self.button("work.document.rich.copy-source", "Copy source URL", Command::CopySource, busy, cx))
                .child(self.button("work.document.rich.clear-source", "Clear source", Command::ClearSource, blocked, cx)))
            .child(row()
                .child(self.button("work.document.rich.save", "Save block revision", Command::Save, blocked, cx))
                .child(self.button("work.document.rich.copy", "Copy block text", Command::CopyText, busy, cx))
                .child(self.button("work.document.rich.discard", "Discard block draft", Command::Discard, busy, cx)))
    }
}
