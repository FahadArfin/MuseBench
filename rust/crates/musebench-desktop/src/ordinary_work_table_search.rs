use super::*;

pub(super) struct Search {
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    _enter: Subscription,
    close_focus: FocusHandle,
    insensitive: bool,
    last: Option<(String, Cell)>,
}

fn escape_closes_find(key: &str, control: bool, alt: bool, shift: bool, platform: bool, held: bool, character: bool, composing: bool) -> bool {
    key == "escape" && !control && !alt && !shift && !platform && !held && !character && !composing
}

impl Search {
    pub(super) fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        [&self.query, &self.replacement].into_iter().any(|input|
            input.update(cx, |field, cx| field.marked_text_range(window, cx).is_some()))
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.query.read(cx).focus_handle(cx).is_focused(window)
            || self.replacement.read(cx).focus_handle(cx).is_focused(window)
            || self.close_focus.is_focused(window)
    }
}

fn match_index(
    matches: &[(Cell, usize)],
    cursor: Cell,
    same: bool,
    previous: bool,
) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let at = matches.partition_point(|(c, _)| *c < cursor);
    let current = matches.get(at).is_some_and(|(c, _)| *c == cursor);
    Some(if current && !same {
        at
    } else if previous {
        if at == 0 {
            matches.len() - 1
        } else {
            at - 1
        }
    } else {
        (at + usize::from(current)) % matches.len()
    })
}

impl Grid {
    pub(super) fn open_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let search = self.search.get_or_insert_with(|| {
            let query = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Find exact text")
                    .validate(|s, _| s.len() <= 1024)
            });
            let replacement = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Replace with")
                    .validate(|s, _| s.len() <= 4096)
            });
            let enter = cx.subscribe_in(&query, window, |view, field, event, w, cx| {
                let InputEvent::PressEnter {
                    secondary: false,
                    shift,
                } = event
                else {
                    return;
                };
                let Some(grid) = view.work.objects.as_ref().and_then(|p| p.table.as_ref()) else {
                    return;
                };
                if !w.is_visible() || !w.is_window_active() || crate::ordinary_startup_view::native_composition()
                    || field.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) { return; }
                if grid
                    .search
                    .as_ref()
                    .is_none_or(|search| &search.query != field)
                    || !field.read(cx).focus_handle(cx).is_focused(w)
                {
                    return;
                }
                let revision = grid.revision;
                let block = grid.source.id().to_owned();
                Grid::dispatch(view, Command::FindNext(*shift), revision, &block, w, cx);
            });
            Search {
                query,
                replacement,
                _enter: enter,
                close_focus: cx.focus_handle(),
                insensitive: false,
                last: None,
            }
        });
        search.query.read(cx).focus_handle(cx).focus(window, cx);
    }

    pub(super) fn toggle_search_case(&mut self) {
        if let Some(search) = &mut self.search {
            search.insensitive = !search.insensitive;
            search.last = None;
        }
    }

    pub(super) fn find_cells(
        &mut self,
        previous: bool,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.query.update(cx, |field, cx| {
            field.marked_text_range(window, cx).is_some()
        }) {
            return;
        }
        let query = search.query.read(cx).value().to_string();
        let same = search
            .last
            .as_ref()
            .is_some_and(|(q, c)| q == &query && *c == self.cursor);
        let matches = match self.source.find_literal_case(&query, true, search.insensitive) {
            Ok(matches) => matches,
            Err(error) => {
                self.message = Some(error.into());
                return;
            }
        };
        let Some(index) = match_index(&matches, self.cursor, same, previous) else {
            search.last = None;
            self.message = Some("No matching cells on this sheet.".into());
            return;
        };
        let (cell, occurrences) = matches[index];
        search.last = Some((query, cell));
        self.select(Selection::between(cell, cell));
        self.message = Some(format!(
            "{} · matching cell {} of {} · {} occurrences in this cell",
            cell.address(),
            index + 1,
            matches.len(),
            occurrences
        ));
    }

    pub(super) fn replace_cells(
        &mut self,
        expected: Selection,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let Some(search) = &self.search else { return };
        if self.selection != expected
            || [&search.query, &search.replacement]
                .into_iter()
                .any(|input| {
                    input.update(cx, |field, cx| {
                        field.marked_text_range(window, cx).is_some()
                    })
                })
        {
            return;
        }
        let query = search.query.read(cx).value();
        let replacement = search.replacement.read(cx).value();
        match self.source.replace_literal_case(expected, &query, &replacement, search.insensitive) {
            Ok(edit) => {
                let Some(&first) = edit.review_cells().and_then(|cells| cells.first()) else {
                    return;
                };
                self.fill_position = 0;
                self.related_page = 0;
                self.pending = Some(edit);
                self.reveal(first);
            }
            Err(reason) => self.message = Some(reason.into()),
        }
    }

    pub(super) fn search_panel(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let group = || div().flex().items_center().gap_2().flex_wrap();
        let Some(search) = &self.search else {
            return group().child(self.button(
                "work.table.find",
                "Find and replace · Ctrl+F",
                Command::Find,
                busy,
                cx,
            ));
        };
        let query = search.query.clone();
        let close_query = query.clone();
        let case_query = query.clone();
        let case_block = self.source.id().to_owned();
        let case_revision = self.revision;
        let close_block = self.source.id().to_owned();
        let close_revision = self.revision;
        let replacement = search.replacement.clone();
        let block = self.source.id().to_owned();
        let revision = self.revision;
        div().flex().flex_col().gap_1()
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let k = &event.keystroke;
                if !window.is_visible() || !window.is_window_active()
                    || !escape_closes_find(k.key.as_str(), k.modifiers.control, k.modifiers.alt,
                        k.modifiers.shift, k.modifiers.platform, event.is_held, event.prefer_character_input,
                        crate::ordinary_startup_view::native_composition()) { return; }
                let Some(grid) = view.work.objects.as_ref().and_then(|p| p.table.as_ref()) else { return; };
                if view.section != crate::ordinary_startup_view::Section::Work || view.closing || view.opening
                    || view.work.busy || grid.pending.is_some() || grid.saving || grid.revision != revision
                    || grid.source.id() != block || grid.search.as_ref().is_none_or(|s|
                        s.query != query || s.replacement != replacement || !s.owns_focus(window, cx)) { return; }
                if [&query, &replacement].into_iter().any(|input|
                    input.update(cx, |field, cx| field.marked_text_range(window, cx).is_some())) { return; }
                window.prevent_default(); cx.stop_propagation();
                Grid::dispatch(view, Command::CloseFind, revision, &block, window, cx);
            }))
            .child(group()
                .child(div().w(px(210.)).child(Input::new(&search.query).aria_label("Find text in this sheet").disabled(busy)))
                .child(self.button("work.table.find.prev","Previous",Command::FindNext(true),busy,cx))
                .child(self.button("work.table.find.next","Next",Command::FindNext(false),busy,cx))
                .child(Button::new("work.table.find.case").label(if search.insensitive {"Match case: off"} else {"Match case: on"})
                    .on_activate(busy, cx.listener(move |view, _, window, cx| {
                        let Some(grid) = view.work.objects.as_ref().and_then(|p| p.table.as_ref()) else { return; };
                        if !window.is_visible() || !window.is_window_active() || crate::ordinary_startup_view::native_composition()
                            || grid.search.as_ref().is_none_or(|s| s.query != case_query || s.composing(window, cx)) { return; }
                        Grid::dispatch(view, Command::ToggleFindCase, case_revision, &case_block, window, cx);
                    })))
                .child(Button::new("work.table.find.close").label("Close find").track_focus(&search.close_focus)
                    .on_activate(busy, cx.listener(move |view, _, window, cx| {
                        let Some(grid) = view.work.objects.as_ref().and_then(|p| p.table.as_ref()) else { return; };
                        if grid.search.as_ref().is_none_or(|s| s.query != close_query) { return; }
                        Grid::dispatch(view, Command::CloseFind, close_revision, &close_block, window, cx);
                    }))))
            .child(group()
                .child(div().w(px(210.)).child(Input::new(&search.replacement).aria_label("Replacement text").disabled(busy)))
                .child(self.button("work.table.find.replace",format!("Review replacements in {}",self.selection.address()),Command::Replace(self.selection),busy,cx)))
            .child(div().text_sm().child("Enter finds the next matching cell. Shift+Enter goes back. Escape closes find and returns to the selected cell. Search includes formula text. Match case is on by default. Turning it off uses Unicode simple case folding, without normalization or multi-character expansions. Replacement affects selected text cells only. It skips formulas and numeric values. A blank replacement removes matched text."))
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn table_find_wraps_and_preserves_row_major_order() {
    let first = Cell { row: 0, column: 2 };
    let last = Cell { row: 4, column: 0 };
    let hits = [(first, 2), (last, 1)];
    assert_eq!(match_index(&hits, first, false, false), Some(0));
    assert_eq!(match_index(&hits, first, true, true), Some(1));
    assert_eq!(match_index(&hits, last, true, false), Some(0));
    assert_eq!(
        match_index(&hits, Cell { row: 1, column: 0 }, false, false),
        Some(1)
    );
    assert_eq!(match_index(&[], last, false, true), None);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn table_find_escape_requires_unmodified_non_composing_key() {
    assert!(escape_closes_find("escape", false, false, false, false, false, false, false));
    assert!(!escape_closes_find("escape", true, false, false, false, false, false, false));
    assert!(!escape_closes_find("escape", false, false, false, false, false, false, true));
    assert!(!escape_closes_find("escape", false, false, false, false, true, false, false));
    assert!(!escape_closes_find("escape", false, false, false, true, false, false, false));
    assert!(!escape_closes_find("enter", false, false, false, false, false, false, false));
}
