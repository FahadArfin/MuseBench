//! Selectable reading sections, source navigation and local search over an immutable document.
use super::*;
use gpui_kit::component::input::{Input, InputState};
use std::ops::Range;

// A single authored paragraph can be megabytes long. Keep the active text
// control small without treating its boundaries as page or search boundaries.
const SECTION_BYTES: usize = 32 * 1024;
const SECTION_LINES: usize = 2048;
const OUTLINE_ROWS: usize = 4;

pub(super) fn handles(v: &Viewer) -> bool {
    matches!(v.snapshot.as_ref().map(|d| &d.content), Some(Content::Office(_) | Content::Text(_) | Content::Html(_)))
}

fn source(doc: &Snapshot) -> Option<&text_view::Document> {
    match &doc.content {
        Content::Text(t) => Some(t),
        Content::Html(page) => Some(&page.source),
        _ => None,
    }
}

fn headings<'a>(v: &Viewer, doc: &'a Snapshot) -> Option<&'a markdown_assets::Gallery> {
    let Content::Text(t) = &doc.content else { return None; };
    if !t.markdown || t.too_large || v.show_source { return None; }
    t.images.get().map(Arc::as_ref).filter(|gallery| !gallery.headings.is_empty())
}

fn text(doc: &Snapshot, page: usize, excerpt: bool) -> &str {
    match &doc.content {
        Content::Office(o) => o.pages.get(page).map_or("", |v| v.as_str()),
        Content::Text(t) if excerpt => &t.excerpt,
        Content::Text(t) => &t.source,
        Content::Html(page) => &page.source.excerpt,
        _ => "",
    }
}

fn after(s: &str, from: usize) -> usize {
    let mut end = (from + SECTION_BYTES).min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    if let Some((i, _)) = s[from..end].match_indices('\n').nth(SECTION_LINES - 1) {
        end = from + i + 1;
    }
    end
}

fn before(s: &str, end: usize) -> usize {
    let mut from = end.saturating_sub(SECTION_BYTES);
    while !s.is_char_boundary(from) {
        from += 1;
    }
    if let Some((i, _)) = s[from..end].rmatch_indices('\n').nth(SECTION_LINES) {
        from += i + 1;
    }
    from
}

#[derive(Clone, Copy)]
struct Hit {
    page: usize,
    start: usize,
    end: usize,
    number: usize,
}

// Stream through Unicode lowercase scalars while remembering their original
// byte positions. Both the match and the resulting selection must start and
// end at complete source characters, even for expanding lowercase mappings.
fn find(
    doc: &Snapshot,
    excerpt: bool,
    query: &str,
    backwards: bool,
    origin: (usize, usize),
    budget: &Deadline,
) -> Result<(Option<Hit>, usize), &'static str> {
    let pattern = query.chars().flat_map(char::to_lowercase).collect::<Vec<_>>();
    if pattern.is_empty() {
        return Ok((None, 0));
    }
    let mut failure = vec![0; pattern.len()];
    for i in 1..pattern.len() {
        let mut j = failure[i - 1];
        while j > 0 && pattern[i] != pattern[j] {
            j = failure[j - 1];
        }
        if pattern[i] == pattern[j] {
            j += 1;
        }
        failure[i] = j;
    }
    let mut positions = vec![None; pattern.len()];
    let mut total = 0;
    let (mut first, mut last, mut candidate) = (None, None, None);
    for page in 0..doc.count() {
        budget.check()?;
        let mut matched = 0usize;
        let mut cursor = 0usize;
        for (index, (byte, ch)) in text(doc, page, excerpt).char_indices().enumerate() {
            if index % 8192 == 0 {
                budget.check()?;
            }
            let mut lower = ch.to_lowercase().peekable();
            let mut at_start = true;
            while let Some(scalar) = lower.next() {
                positions[cursor] = at_start.then_some(byte);
                cursor = (cursor + 1) % pattern.len();
                at_start = false;
                while matched > 0 && scalar != pattern[matched] {
                    matched = failure[matched - 1];
                }
                if scalar == pattern[matched] {
                    matched += 1;
                }
                if matched == pattern.len() {
                    // The next overwrite slot now contains the first scalar of this match.
                    if let Some(start) = positions[cursor].filter(|_| lower.peek().is_none()) {
                        total += 1;
                        let hit = Hit { page, start, end: byte + ch.len_utf8(), number: total };
                        first.get_or_insert(hit);
                        last = Some(hit);
                        if (backwards && (page, start) < origin)
                            || (!backwards && candidate.is_none() && (page, start) >= origin)
                        {
                            candidate = Some(hit);
                        }
                        matched = 0;
                    } else {
                        matched = failure[matched - 1];
                    }
                }
            }
        }
    }
    Ok((candidate.or(if backwards { last } else { first }), total))
}

struct Search {
    query: Entity<InputState>,
    destination: Entity<InputState>,
    previous: String,
    hit: Option<Hit>,
    message: String,
}
impl Search {
    fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        Self {
            query: cx.new(|cx| InputState::new(w, cx)
                .placeholder("Find text").validate(|s, _| s.len() <= 1024)),
            destination: cx.new(|cx| InputState::new(w, cx)
                .placeholder("Number").validate(|s, _| s.len() <= 7 && s.bytes().all(|b| b.is_ascii_digit()))),
            hit: None,
            previous: String::new(),
            message: String::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct Reader {
    owner: Option<u64>,
    page: usize,
    excerpt: bool,
    fragment: Range<usize>,
    stamp: u64,
    initial: Option<Range<usize>>,
    search: Option<Search>,
    outline: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Find,
    GoTo,
    Close,
    Next,
    Previous,
    Jump,
    Earlier,
    Later,
    Copy,
    Outline,
    Heading { stamp: u64, index: usize },
}

// Reader shortcuts never consume character input, repeats or unrelated modifiers.
fn reading_key_action(e: &KeyDownEvent, reader_focused: bool, search_open: bool,
    outline_open: bool, query_focused: bool, destination_focused: bool) -> Option<Action> {
    let key = e.keystroke.key.as_str();
    let m = &e.keystroke.modifiers;
    if e.is_held || e.prefer_character_input || m.alt || m.platform || m.function { return None; }
    if m.control {
        if m.shift { return None; }
        return match key { "f" => Some(Action::Find), "g" => Some(Action::GoTo), _ => None };
    }
    if key == "escape" && !m.shift {
        return if outline_open { Some(Action::Outline) } else if search_open { Some(Action::Close) } else { None };
    }
    if !search_open { return None; }
    if key == "enter" && destination_focused && !m.shift { return Some(Action::Jump); }
    if key == "f3" && reader_focused || key == "enter" && query_focused {
        return Some(if m.shift { Action::Previous } else { Action::Next });
    }
    None
}

impl Reader {
    // The project index has already chosen an exact occurrence. Seed the
    // normal selectable reader with its original UTF-8 byte boundaries.
    pub(super) fn reveal_project_hit(&mut self, doc: &Snapshot, bytes: Range<usize>,
        query: &str, line: usize, column: usize, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        let Content::Text(t) = &doc.content else { return false };
        if t.too_large || bytes.is_empty() || t.source.get(bytes.clone()).is_none() { return false; }
        *self = Self::default();
        self.moving(doc, 0, false);
        let s: &str = t.source.as_ref();
        let start = s[..bytes.start].char_indices().rev().take(120)
            .take_while(|(_, c)| *c != '\n').last().map_or(bytes.start, |(i, _)| i);
        self.fragment = start..after(s, start).max(bytes.end);
        self.initial = Some(bytes.start - start..bytes.end - start);
        let mut search = Search::new(w, cx);
        search.query.update(cx, |input, cx| input.set_value(query.to_owned(), w, cx));
        search.previous = query.to_owned();
        search.hit = Some(Hit { page: 0, start: bytes.start, end: bytes.end, number: 0 });
        search.message = format!("Project match · line {line}, column {column}");
        self.search = Some(search);
        true
    }

    pub(super) fn moving(&mut self, doc: &Snapshot, page: usize, source: bool) {
        if self.owner != Some(doc.stamp) {
            *self = Self::default();
            self.owner = Some(doc.stamp);
            self.excerpt = source || matches!(&doc.content, Content::Text(t) if t.too_large)
                || matches!(doc.content, Content::Html(_));
        } else if self.page == page {
            return;
        }
        self.page = page;
        let s = text(doc, page, self.excerpt);
        self.fragment = 0..after(s, 0);
        self.clear_selection();
    }
    pub(super) fn clear_selection(&mut self) {
        self.stamp = NEXT_DOCUMENT_VIEW.fetch_add(1, Ordering::Relaxed);
        self.initial = None;
        if let Some(search) = &mut self.search {
            search.hit = None;
            search.message.clear();
        }
    }
    pub(super) fn reading_text(&self) -> bool {
        self.search.is_some()
    }
    pub(super) fn fragment_id(&self) -> usize { self.stamp as usize }

    fn line(&mut self, doc: &Snapshot, number: usize, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        let Some(t) = source(doc) else { return false };
        let lines = t.lines(self.excerpt);
        if self.owner != Some(doc.stamp) || number == 0 || number > lines.len() { return false; }
        let s = text(doc, 0, self.excerpt);
        let start = lines[number - 1] as usize;
        let end = after(s, start);
        let line_end = lines.get(number).map_or(s.len(), |n| *n as usize);
        let selection = s[start..line_end.min(end)].trim_end_matches(['\r', '\n']);
        self.clear_selection();
        self.outline = None;
        self.fragment = start..end;
        if !selection.is_empty() { self.initial = Some(0..selection.len()); }
        let search = self.search.get_or_insert_with(|| Search::new(w, cx));
        search.destination.update(cx, |input, cx| input.set_value(number.to_string(), w, cx));
        let detail = if selection.is_empty() { " · empty line" }
            else if line_end > end { " · beginning of a long line" } else { "" };
        search.message = format!("Line {number} of {}{detail}", lines.len());
        true
    }
    pub(super) fn visible(&self, v: &Viewer, doc: &Snapshot) -> bool {
        if self.owner != Some(doc.stamp) || self.page != v.page {
            return false;
        }
        match &doc.content {
            Content::Office(o) => v.slide_text || o.word_layout.is_none()
                && o.layouts.get(v.page).and_then(Option::as_ref).is_none(),
            Content::Text(_) => self.reading_text(),
            Content::Html(_) => v.show_source && self.reading_text(),
            _ => false,
        }
    }
    pub(super) fn field(&self, v: &Viewer, doc: &Snapshot, zoom: u32) -> AnyElement {
        let s = text(doc, self.page, self.excerpt);
        match s.get(self.fragment.clone()) {
            Some(value) if !value.is_empty() => text_view::reading_field(
                self.stamp,
                value,
                &v.selection,
                self.initial.clone(),
                zoom,
            ),
            _ => div().child("No body text in this section.").into_any_element(),
        }
    }
    pub(super) fn quote(&self, v: &Viewer, cx: &App) -> Option<String> {
        v.selection.quote(self.stamp, false, cx)
    }
    pub(super) fn text_focused(&self, v: &Viewer, w: &Window, cx: &App) -> bool {
        v.selection.focused(self.stamp, w, cx)
            || v.snapshot.as_ref().is_some_and(|d| v.selection.focused(d.stamp, w, cx))
    }
    pub(super) fn input_focused(&self, w: &Window, cx: &App) -> bool {
        self.search.as_ref().is_some_and(|s|
            s.query.read(cx).focus_handle(cx).is_focused(w)
            || s.destination.read(cx).focus_handle(cx).is_focused(w)
        )
    }
    pub(super) fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.search.as_ref().is_some_and(|s| {
            s.query.update(cx, |field,cx| field.marked_text_range(w,cx).is_some())
                || s.destination.update(cx, |field,cx| field.marked_text_range(w,cx).is_some())
        })
    }
    pub(super) fn key(&self, e: &KeyDownEvent, reader_focused: bool, w: &Window, cx: &App) -> Option<Action> {
        let query = self.search.as_ref().is_some_and(|s| s.query.read(cx).focus_handle(cx).is_focused(w));
        let destination = self.search.as_ref().is_some_and(|s| s.destination.read(cx).focus_handle(cx).is_focused(w));
        reading_key_action(e, reader_focused, self.search.is_some(), self.outline.is_some(), query, destination)
    }
}

impl OrdinaryStartupView {
    pub(super) fn reading_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.document_viewer.as_mut() else { return };
        if !handles(v) || v.pending || v.saving || v.comments.writing
            || v.comments.speech_busy() || v.comments.capturing
        {
            return;
        }
        let Some(doc) = v.snapshot.clone() else { return };
        let opening_source = matches!(doc.content, Content::Html(_)) && !v.show_source;
        if opening_source && !matches!(action, Action::Find | Action::GoTo) { return; }
        if matches!(doc.content, Content::Html(_)) && !html_view::source_mode(v, true, cx) {
            cx.notify();
            return;
        }
        let page = v.page;
        let zoom = v.zoom;
        let serial = v.serial;
        let office = matches!(doc.content, Content::Office(_));
        match action {
            Action::Outline => {
                if v.reading.outline.take().is_none() {
                    let Some(gallery) = headings(v, &doc) else { return };
                    let current = source(&doc).map_or(1, |t| t.lines(false)
                        .partition_point(|n| (*n as usize) <= v.reading.fragment.start));
                    let index = gallery.headings.partition_point(|h| h.line <= current).saturating_sub(1);
                    v.reading.outline = Some(index / OUTLINE_ROWS);
                }
                cx.notify();
            }
            Action::Heading { stamp, index } => {
                if stamp != doc.stamp || v.reading.outline != Some(index / OUTLINE_ROWS) { return; }
                let Some(line) = headings(v, &doc).and_then(|g| g.headings.get(index)).map(|h| h.line)
                    else { return };
                if v.reading.line(&doc, line, w, cx) {
                    v.focus.focus(w, cx);
                    self.show_document_page(page, zoom, cx);
                }
            }
            Action::Find | Action::GoTo => {
                let is_jump = matches!(action, Action::GoTo) && (doc.count() > 1 || source(&doc).is_some());
                v.reading.outline = None;
                let search = v.reading.search.get_or_insert_with(|| Search::new(w, cx));
                let field = if is_jump { &search.destination } else { &search.query };
                field.update(cx, |input, cx| {
                    let end = input.value().len();
                    input.set_selected_range(0..end, cx);
                    input.focus(w, cx);
                });
                if opening_source {
                    // Match the source-toggle path. Project ownership must be
                    // rechecked before the first text fragment is exposed.
                    self.show_document_page(page, zoom, cx);
                    return;
                }
                cx.notify();
            }
            Action::Close => {
                v.reading.search = None;
                if !office {
                    v.reading = Reader::default();
                    v.reading.moving(&doc, page, v.show_source);
                }
                v.focus.focus(w, cx);
                if matches!(&doc.content, Content::Text(t) if t.markdown && !v.show_source && t.images.get().is_none()) {
                    self.show_document_page(page, zoom, cx);
                    return;
                }
                cx.notify();
            }
            Action::Copy => {
                if !v.reading.visible(v, &doc) { return; }
                let selected = v.reading.quote(v, cx);
                if let Some(value) = selected {
                    cx.write_to_clipboard(ClipboardItem::new_string(value));
                    v.notice = "Selected text copied.".into();
                } else {
                    v.notice = "Select text in the reading field first.".into();
                }
                cx.notify();
            }
            Action::Earlier | Action::Later => {
                if !v.reading.visible(v, &doc) { return; }
                let reader = &mut v.reading;
                let s = text(&doc, page, reader.excerpt);
                let from = reader.fragment.start;
                let end = reader.fragment.end;
                reader.fragment = match action {
                    Action::Earlier if from > 0 => before(s, from)..from,
                    Action::Later if end < s.len() => end..after(s, end),
                    _ => return,
                };
                reader.clear_selection();
                self.show_document_page(page, zoom, cx);
            }
            Action::Jump => {
                let Some(search) = &mut v.reading.search else { return };
                let target = search.destination.read(cx).value().parse::<usize>().ok();
                if let Some(t) = source(&doc) {
                    let count = t.lines(v.reading.excerpt).len();
                    let Some(line) = target.filter(|n| (1..=count).contains(n)) else {
                        search.message = format!("Enter a line number from 1 to {count}.");
                        cx.notify();
                        return;
                    };
                    if v.reading.line(&doc, line, w, cx) {
                        v.focus.focus(w, cx);
                        self.show_document_page(page, zoom, cx);
                    }
                    return;
                }
                let Some(target) = target.filter(|i| (1..=doc.count()).contains(i)) else {
                    search.message = format!("Enter a number from 1 to {}.", doc.count());
                    cx.notify();
                    return;
                };
                v.focus.focus(w, cx);
                v.reading.clear_selection();
                let s = text(&doc, target - 1, v.reading.excerpt);
                v.reading.fragment = 0..after(s, 0);
                self.show_document_page(target - 1, zoom, cx);
            }
            Action::Next | Action::Previous => {
                let Some(search) = &mut v.reading.search else { return };
                let query = search.query.read(cx).value().to_string();
                if query.is_empty() {
                    search.message = "Enter text to find.".into();
                    cx.notify();
                    return;
                }
                let backwards = matches!(action, Action::Previous);
                let origin = match search.hit.filter(|_| search.previous == query) {
                    Some(h) => (h.page, if backwards { h.start } else { h.end }),
                    None => (page, if backwards { usize::MAX } else { v.reading.fragment.start }),
                };
                let excerpt = v.reading.excerpt;
                let owner = v.project.as_ref().and_then(|p| p.owner.clone());
                let budget = Deadline::new(v.live.clone());
                let snapshot = doc.clone();
                search.message = "Finding text…".into();
                v.pending = true;
                let task = cx.background_executor().spawn(async move {
                    if let Some(owner) = &owner {
                        project::verify(owner, &budget)?;
                    }
                    let result = find(&snapshot, excerpt, &query, backwards, origin, &budget)?;
                    if let Some(owner) = &owner { project::verify(owner, &budget)?; }
                    budget.check()?;
                    Ok::<_, &'static str>((query, result))
                });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        let Some(v) = this.document_viewer.as_mut().filter(|v| v.serial == serial
                            && v.snapshot.as_ref().is_some_and(|d| d.stamp == doc.stamp)) else { return };
                        v.pending = false;
                        cx.notify();
                        let Some(search) = v.reading.search.as_mut() else { return };
                        let (query, hit, count) = match result {
                            Err(reason) => {
                                if reason == project::STALE {
                                    v.snapshot = None;
                                    v.reading = Default::default();
                                    v.html = None;
                                    if let Some(p) = &mut v.project { p.invalidate(); }
                                }
                                v.notice = reason.into();
                                return;
                            }
                            Ok((query, _)) if search.query.read(cx).value().to_string() != query => {
                                search.message.clear();
                                return;
                            }
                            Ok((_, (None, _))) => {
                                search.hit = None;
                                search.message = "No matching text.".into();
                                return;
                            }
                            Ok((query, (Some(hit), count))) => (query, hit, count),
                        };
                        if office { v.slide_text = true; }
                        let reader = &mut v.reading;
                        reader.moving(&doc, hit.page, v.show_source);
                        reader.clear_selection();
                        let s = text(&doc, hit.page, excerpt);
                        // Place the match near the beginning, including enough context
                        // to distinguish adjacent matches and both sides of a chunk edge.
                        let start = s[..hit.start].char_indices().rev().take(120)
                            .take_while(|(_, c)| *c != '\n').last().map_or(hit.start, |(i, _)| i);
                        reader.fragment = start..after(s, start).max(hit.end);
                        reader.initial = Some(hit.start - start..hit.end - start);
                        if let Some(search) = &mut reader.search {
                            search.previous = query;
                            search.hit = Some(hit);
                            search.message = if let Some(t) = source(&doc) {
                                let line = t.lines(excerpt).partition_point(|b| (*b as usize) <= hit.start);
                                format!("Match {} of {count} · line {line}", hit.number)
                            } else {
                                format!("Match {} of {count} · {} {}", hit.number, doc.unit(), hit.page + 1)
                            };
                        }
                        this.show_document_page(hit.page, zoom, cx);
                    });
                }).detach();
                cx.notify();
            }
        }
    }

    pub(super) fn reading_controls(
        &self,
        mut controls: Div,
        v: &Viewer,
        doc: &Snapshot,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if headings(v, doc).is_some() {
            controls = controls.child(Button::new("ordinary.document.outline.open")
                .label(if v.reading.outline.is_some() { "Hide headings" } else { "Markdown headings" })
                .on_activate(disabled, cx.listener(|view, _, w, cx| view.reading_action(Action::Outline, w, cx))));
        }
        if !v.reading.reading_text() {
            let label = match &doc.content {
                Content::Html(_) if doc.bytes > DOCUMENT_SOURCE_EXCERPT => "Find in HTML excerpt",
                Content::Html(_) => "Find in HTML source",
                Content::Text(t) if (v.show_source || t.too_large) && doc.bytes > DOCUMENT_SOURCE_EXCERPT => "Find in source excerpt",
                Content::Text(t) if t.markdown => "Find in Markdown",
                Content::Office(_) if doc.count() > 1 => "Find or go to…",
                _ => "Find text",
            };
            controls = controls.child(Button::new("ordinary.document.reading.open")
                .label(label)
                .on_activate(disabled, cx.listener(|view, _, w, cx| view.reading_action(Action::Find, w, cx))));
        }
        if v.reading.visible(v, doc) {
            let reader = &v.reading;
            if reader.fragment.start > 0 {
                controls = controls.child(Button::new("ordinary.document.reading.earlier")
                    .label("Earlier text")
                    .on_activate(disabled, cx.listener(|view, _, w, cx| view.reading_action(Action::Earlier, w, cx))));
            }
            if reader.fragment.end < text(doc, v.page, reader.excerpt).len() {
                controls = controls.child(Button::new("ordinary.document.reading.later")
                    .label("Later text")
                    .on_activate(disabled, cx.listener(|view, _, w, cx| view.reading_action(Action::Later, w, cx))));
            }
            controls = controls.child(Button::new("ordinary.document.reading.copy")
                .label("Copy selected text")
                .on_activate(disabled, cx.listener(|view, _, w, cx| view.reading_action(Action::Copy, w, cx))));
        }
        controls
    }

    pub(super) fn markdown_outline(
        &self, v: &Viewer, doc: &Snapshot, disabled: bool, cx: &mut Context<Self>,
    ) -> Option<Div> {
        let page = v.reading.outline?;
        let gallery = headings(v, doc)?;
        let stamp = doc.stamp;
        let count = gallery.headings.len();
        let start = page * OUTLINE_ROWS;
        let end = (start + OUTLINE_ROWS).min(count);
        let cap = if gallery.more_headings { " · first 512 only" } else { "" };
        let title = format!("Jump to a Markdown source line · headings {}–{end} of {count}{cap}", start + 1);
        let mut header = div().flex().flex_wrap().gap_2().items_center()
            .child(div().id("ordinary.document.outline.title").role(Role::Heading).aria_label(title.clone()).child(title));
        if count > OUTLINE_ROWS {
            for (id, label, next) in [
                ("ordinary.document.outline.previous", "Previous headings", page.saturating_sub(1)),
                ("ordinary.document.outline.next", "Next headings", (page + 1).min((count - 1) / OUTLINE_ROWS)),
            ] {
                header = header.child(Button::new(id).label(label)
                    .on_activate(disabled || next == page, cx.listener(move |this, _, _, cx| {
                        let Some(view) = this.document_viewer.as_mut().filter(|view| !view.pending && !view.saving
                            && view.snapshot.as_ref().is_some_and(|d| d.stamp == stamp)
                            && view.reading.outline == Some(page)) else { return };
                        view.reading.outline = Some(next);
                        cx.notify();
                    })));
            }
        }
        let mut area = div().flex().flex_col().gap_1().child(header);
        for (index, heading) in gallery.headings.iter().enumerate().take(end).skip(start) {
            let label = format!("{} · line {}", heading.label, heading.line);
            area = area.child(Button::new(SharedString::from(format!("ordinary.document.outline.heading.{index}")))
                .label(label).on_activate(disabled, cx.listener(move |view, _, w, cx|
                    view.reading_action(Action::Heading { stamp, index }, w, cx))));
        }
        Some(area)
    }

    pub(super) fn reading_bar(
        &self, v: &Viewer, doc: &Snapshot, disabled: bool, cx: &mut Context<Self>,
    ) -> Option<Div> {
        let search = v.reading.search.as_ref()?;
        let label = match &doc.content {
            Content::Text(_) | Content::Html(_) if v.reading.excerpt && doc.bytes > DOCUMENT_SOURCE_EXCERPT =>
                "Searching the first 256 KiB of source",
            Content::Html(_) => "HTML source",
            Content::Text(t) if t.markdown => "Markdown source",
            Content::Text(_) => "Document text",
            Content::Office(o) if o.slides => "Slide text",
            _ => "Document body",
        };
        let mut bar = div().flex().flex_wrap().gap_2().items_center()
            .child(label)
            .child(div().w(px(235.)).child(Input::new(&search.query).aria_label("Find document text")))
            .child(Button::new("ordinary.document.reading.previous").label("Previous match")
                .on_activate(disabled, cx.listener(|view, _, w, cx| view.reading_action(Action::Previous, w, cx))))
            .child(Button::new("ordinary.document.reading.next").label("Next match")
                .on_activate(disabled, cx.listener(|view, _, w, cx| view.reading_action(Action::Next, w, cx))));
        if doc.count() > 1 || source(doc).is_some() {
            let (input, action) = if source(doc).is_some() {
                ("Line number", "Go to line")
            } else if doc.unit() == "Slide" {
                ("Slide number", "Go to slide")
            } else {
                ("Reading section number", "Go to section")
            };
            bar = bar.child(div().w(px(98.)).child(Input::new(&search.destination).aria_label(input)))
                .child(Button::new("ordinary.document.reading.jump").label(action)
                    .on_activate(disabled, cx.listener(|view, _, w, cx| view.reading_action(Action::Jump, w, cx))));
        }
        bar = bar.child(Button::new("ordinary.document.reading.close").label("Close find")
            .on_activate(disabled, cx.listener(|view, _, w, cx| view.reading_action(Action::Close, w, cx))));
        if !search.message.is_empty() {
            bar = bar.child(div().id("ordinary.document.reading.status")
                .role(Role::Status).aria_label(search.message.clone()).child(search.message.clone()));
        }
        Some(bar)
    }
}

#[cfg(test)]
mod reader_shortcut_guard_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn reader_keys_reject_extra_modifiers_unfocused_search_and_character_input() {
        let mut event = KeyDownEvent { keystroke: Keystroke::parse("f3").unwrap(), is_held:false, prefer_character_input:false };
        assert_eq!(reading_key_action(&event,true,true,false,false,false),Some(Action::Next));
        assert_eq!(reading_key_action(&event,false,true,false,false,false),None);
        event.keystroke = Keystroke::parse("shift-f3").unwrap();
        assert_eq!(reading_key_action(&event,true,true,false,false,false),Some(Action::Previous));
        event.keystroke = Keystroke::parse("ctrl-f3").unwrap();
        assert_eq!(reading_key_action(&event,true,true,false,false,false),None);
        event.keystroke = Keystroke::parse("alt-f3").unwrap();
        assert_eq!(reading_key_action(&event,true,true,false,false,false),None);
        event.keystroke = Keystroke::parse("ctrl-g").unwrap();
        assert_eq!(reading_key_action(&event,true,true,false,false,false),Some(Action::GoTo));
        event.prefer_character_input = true;
        assert_eq!(reading_key_action(&event,true,true,false,false,false),None);
        event.prefer_character_input = false; event.is_held = true;
        assert_eq!(reading_key_action(&event,true,true,false,false,false),None);
        event.is_held = false; event.keystroke = Keystroke::parse("shift-enter").unwrap();
        assert_eq!(reading_key_action(&event,true,true,false,false,true),None);
        assert_eq!(reading_key_action(&event,true,true,false,true,false),Some(Action::Previous));
    }
}
