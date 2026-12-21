//! Search only the in-memory file comments. A hit is an original row index,
//! never a replacement list or an attachment selection.
use super::*;
use gpui_kit::component::input::{Input, InputState};

fn matches(rows: &[FileComment], query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    rows.iter().enumerate().filter_map(|(i, row)| {
        (needle.is_empty() || row.note.to_lowercase().contains(&needle)
            || row.quote.as_ref().is_some_and(|q| q.to_lowercase().contains(&needle)))
            .then_some(i)
    }).collect()
}

fn step(hits: &[usize], selected: Option<usize>, previous: bool) -> Option<usize> {
    if hits.is_empty() { return None; }
    let current = selected.and_then(|row| hits.iter().position(|i| *i == row));
    let next = match (current, previous) {
        (None, true) | (Some(0), true) => hits.len() - 1,
        (None, false) => 0,
        (Some(i), true) => i - 1,
        (Some(i), false) => (i + 1) % hits.len(),
    };
    Some(hits[next])
}

pub(super) struct Search {
    field: Entity<InputState>,
    _change: Subscription,
    selected: Option<(u64, usize)>,
    reveal: Cell<bool>,
}

impl Search {
    fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let field = cx.new(|cx| InputState::new(w, cx)
            .placeholder("Find notes or quotes")
            .validate(|s, _| s.encode_utf16().take(257).count() <= 256 && !s.chars().any(char::is_control)));
        let change = cx.subscribe_in(&field, w, |view, input, event, _, cx| {
            if !matches!(event, InputEvent::Change) { return; }
            if let Some(search) = view.document_viewer.as_mut().and_then(|v| v.comments.search.as_mut())
                .filter(|s| s.field.entity_id() == input.entity_id())
            {
                search.selected = None;
                search.reveal.set(false);
                cx.notify();
            }
        });
        field.read(cx).focus_handle(cx).focus(w, cx);
        Self { field, _change: change, selected: None, reveal: Cell::new(false) }
    }

    pub(super) fn focused_composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.focused(w, cx) && self.field.update(cx, |field,cx| field.marked_text_range(w,cx).is_some())
    }

    pub(super) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.field.read(cx).focus_handle(cx).is_focused(w)
    }

    pub(super) fn current(&self, revision: u64) -> Option<usize> {
        self.selected.filter(|(r, _)| *r == revision).map(|(_, index)| index)
    }

    // A page change may finish asynchronously. Center only once the target
    // raster is present, then leave manual scrolling alone.
    pub(super) fn reveal_pdf(&self, v: &Viewer) {
        if !self.reveal.get() { return; }
        let Some((_, width, height)) = &v.raster else { return };
        let Some(row) = self.current(v.comments.history.revision)
            .and_then(|i| v.comments.rows.get(i)) else { return };
        if row.page as usize != v.page + 1 { return; }
        let scroll = &v.pdf_text.scroll;
        let size = scroll.bounds().size;
        let x = (row.x as f32 * *width - f32::from(size.width) / 2.).max(0.);
        let y = (row.y as f32 * *height - f32::from(size.height) / 2.).max(0.);
        self.reveal.set(false);
        scroll.set_offset(gpui_kit::point(px(-x), px(-y)));
    }
}

impl OrdinaryStartupView {
    fn find_file_comment(
        &mut self, stamp: u64, revision: u64, field: EntityId, previous: Option<bool>,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(v) = &mut self.document_viewer else { return };
        let Some(search) = v.comments.search.as_ref().filter(|s| s.field.entity_id() == field) else { return };
        if crate::ordinary_startup_view::native_composition()
            || search.field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
        { return; }
        let Some(previous) = previous else {
            v.comments.search = None;
            v.focus.focus(w, cx);
            cx.notify();
            return;
        };
        if !list_ready(v, stamp, revision) { return; }
        let hits = matches(&v.comments.rows, search.field.read(cx).value().as_ref());
        let Some(index) = step(&hits, search.current(revision), previous) else { return };
        let Some(target) = (v.comments.rows[index].page as usize).checked_sub(1)
            .filter(|page| v.snapshot.as_ref().is_some_and(|doc| *page < doc.count())) else { return };
        search.field.read(cx).focus_handle(cx).focus(w, cx);
        if let Some(search) = &mut v.comments.search {
            search.selected = Some((revision, index));
            search.reveal.set(true);
        }
        let zoom = v.zoom;
        if target != v.page { self.show_document_page(target, zoom, cx); }
        cx.notify();
    }

    pub(super) fn comment_search_controls(
        &self, v: &Viewer, stamp: u64, revision: u64, cx: &mut Context<Self>,
    ) -> (Div, Vec<usize>) {
        let blocked = !list_ready(v, stamp, revision);
        let rows = &v.comments.rows;
        let bar = div().flex().flex_wrap().items_center().gap_1();
        let Some(search) = &v.comments.search else {
            let open = Button::new("ordinary.document.comments.find").label("Find comments")
                .on_activate(blocked, cx.listener(move |view, _, w, cx| {
                    let Some(v) = &mut view.document_viewer else { return };
                    if list_ready(v, stamp, revision) && v.comments.search.is_none() {
                        v.comments.search = Some(Search::new(w, cx));
                        cx.notify();
                    }
                }));
            return (bar.child(open), (0..rows.len()).collect());
        };
        let field = search.field.entity_id();
        let input = search.field.clone();
        let hits = matches(rows, input.read(cx).value().as_ref());
        let current = search.current(revision).filter(|i| hits.contains(i));
        let status = if let Some((pos, index)) = current.and_then(|index|
            hits.iter().position(|i| *i == index).map(|pos| (pos, index)))
        {
            format!("Match {} of {} · Comment {}", pos + 1, hits.len(), index + 1)
        } else if hits.is_empty() {
            "No matching comments".to_owned()
        } else {
            format!("{} {} · Enter for next, Shift+Enter for previous", hits.len(),
                if hits.len() == 1 { "match" } else { "matches" })
        };
        let mut bar = bar.child(div().id("ordinary.document.comments.query").w(px(200.)).child(Input::new(&input)
            .aria_label("Find file comments and quoted text"))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, w, cx| {
                let key = &event.keystroke;
                if key.modifiers.control || key.modifiers.alt || key.modifiers.platform
                    || !input.read(cx).focus_handle(cx).is_focused(w)
                    || crate::ordinary_startup_view::native_composition()
                    || input.update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
                { return; }
                let action = match key.key.as_str() {
                    "enter" => Some(key.modifiers.shift),
                    "escape" => None,
                    _ => return,
                };
                view.find_file_comment(stamp, revision, field, action, w, cx);
                w.prevent_default();
                cx.stop_propagation();
            })));
        for (id, label, action) in [
            ("ordinary.document.comments.prev", "Previous comment match", Some(true)),
            ("ordinary.document.comments.next", "Next comment match", Some(false)),
            ("ordinary.document.comments.clear", "Show all comments", None),
        ] {
            bar = bar.child(Button::new(id).label(label)
                .on_activate(action.is_some() && (blocked || hits.is_empty()),
                    cx.listener(move |view, _, w, cx| view.find_file_comment(stamp, revision, field, action, w, cx))));
        }
        let bar = bar.child(div().id("ordinary.document.comments.matches").role(Role::Status)
            .aria_label(status.clone()).child(status));
        (bar, current.map_or(hits, |index| vec![index]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(note: &str, quote: Option<&str>, page: u32) -> FileComment {
        FileComment { note: note.into(), quote: quote.map(str::to_owned), page, x: 0.25, y: 0.75 }
    }

    #[::core::prelude::v1::test]
    fn viewer_comment_search_matches_notes_and_quotes_in_original_order() {
        let rows = [comment("Ärger", Some("ÄRGER"), 3), comment("other", None, 2),
            comment("Review this", Some("more ärger"), 1)];
        assert_eq!(matches(&rows, " ÄRGER "), [0, 2]);
        assert_eq!(matches(&rows, " "), [0, 1, 2]);
        assert!(matches(&rows, "unknown").is_empty());
        assert_eq!(rows[0].page, 3);
    }

    #[::core::prelude::v1::test]
    fn viewer_comment_search_cycles_both_directions_and_tolerates_missing_rows() {
        assert_eq!(step(&[], None, false), None);
        assert_eq!(step(&[1, 3], None, true), Some(3));
        assert_eq!(step(&[1, 3], Some(1), true), Some(3));
        assert_eq!(step(&[1, 3], Some(3), false), Some(1));
        assert_eq!(step(&[1, 3], Some(2), false), Some(1));
        assert_eq!(step(&[4], Some(4), true), Some(4));
    }
}
