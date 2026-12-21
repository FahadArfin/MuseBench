//! A snapshot for reading related and archived chats. Following a link here
//! does not select, restore or start a chat, or replace the current draft.
use super::*;
use crate::ordinary_message_text::SourceReader;
use gpui_kit::component::input::TextareaState;
use musebench_core::history_find::LiteralQuery;
use musebench_platform::ordinary_profile::OrdinarySavedRelations;
use std::ops::Range;

#[path = "ordinary_chat_library_excerpt.rs"]
mod excerpt;

const PART: usize = 12 * 1024;
const LINKS: usize = 6;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OmittedSize {
    text_bytes: u64,
    metadata_bytes: u64,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    revision: String,
    role: String,
    at: Option<String>,
    text: String,
    truncated: bool,
    attachments: Vec<String>,
    unverified: bool,
    #[serde(default, rename = "omittedSize")]
    omitted_size: Option<OmittedSize>,
    #[serde(skip)]
    hit: Option<Range<usize>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Link {
    label: String,
    target: Row,
    cut: Option<String>,
    #[serde(default)]
    missing_cut: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Transcript {
    owner: Row,
    messages: Vec<Entry>,
    coverage: Option<String>,
    links: Vec<Link>,
    parent_unavailable: bool,
    links_limited: bool,
    index: Option<usize>,
    #[serde(default)]
    older: bool,
    #[serde(default)]
    newer: bool,
}

pub(super) struct Reading {
    chat: Transcript,
    current: usize,
    part: usize,
    ranges: Vec<Range<usize>>,
    links_page: usize,
    field: Option<SourceReader>,
    excerpt: Option<excerpt::Review>,
    trail: Vec<Row>,
    paged: bool,
    match_origin: Option<Row>,
}

fn same_match_origin(reviewed: &Row, current: &Row, owner: &Row) -> bool {
    reviewed.message_id.is_some() && reviewed.message_revision.is_some()
        && reviewed.id == current.id && reviewed.project_id == current.project_id
        && reviewed.updated_at == current.updated_at && reviewed.archived == current.archived
        && reviewed.message_id == current.message_id && reviewed.message_revision == current.message_revision
        && reviewed.match_offset == current.match_offset && reviewed.match_text == current.match_text
        && reviewed.id == owner.id && reviewed.project_id == owner.project_id
        && reviewed.updated_at == owner.updated_at && reviewed.archived == owner.archived
}

fn hit(text: &str, query: &LiteralQuery) -> Option<Range<usize>> {
    let (start, length) = query.find(text, true, None)??;
    let mut first = None;
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units == start { first = Some(byte); }
        units += ch.len_utf16();
        if units == start + length { return Some(first?..byte + ch.len_utf8()); }
    }
    None
}

fn exact_hit(text: &str, query: &LiteralQuery, wanted: usize) -> Option<Range<usize>> {
    let mut cursor = None;
    loop {
        let (start, length) = query.find(text, true, cursor)??;
        if start > wanted { return None; }
        if start == wanted {
            let mut first = None; let mut units = 0;
            for (byte, ch) in text.char_indices() {
                if units == start { first = Some(byte); }
                units += ch.len_utf16();
                if units == start + length { return Some(first?..byte + ch.len_utf8()); }
            }
            return None;
        }
        cursor = Some(start);
    }
}

// Library parts use UTF-8 byte ranges. The Code reader pages by UTF-16
// units and displays a split surrogate pair at the start of its second page.
fn body_offset(text: &str, start: usize) -> usize {
    let units = text[..start].encode_utf16().count();
    let last = units + text[start..].chars().next().map_or(1, char::len_utf16) - 1;
    last / saved_history::BODY_UNITS * saved_history::BODY_UNITS
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn library_part_restores_utf16_page_including_split_surrogates() {
    let mut text = "月".repeat(4096);
    assert_eq!(body_offset(&text, text.len()), 0);
    text.push_str(&"a".repeat(saved_history::BODY_UNITS - 4096 - 1));
    let start = text.len();
    text.push('🌙');
    assert_eq!(body_offset(&text, start), saved_history::BODY_UNITS);
}

fn parts(message: &Entry) -> (Vec<Range<usize>>, usize) {
    let text = &message.text;
    let mut start = 0;
    let mut ranges = Vec::new();
    let mut part = 0;
    loop {
        let mut end = (start + PART).min(text.len());
        while !text.is_char_boundary(end) { end -= 1; }
        if let Some(hit) = &message.hit {
            if (start..end).contains(&hit.start) {
                end = end.max(hit.end);
                part = ranges.len();
            }
        }
        if text.as_bytes().get(end) == Some(&b'\n') && text[..end].ends_with('\r') { end += 1; }
        ranges.push(start..end);
        if end == text.len() { break; }
        start = end;
    }
    (ranges, part)
}

impl Reading {
    pub(super) fn reviewing_excerpt(&self) -> bool { self.excerpt.is_some() }

    fn position(&self) -> Row {
        let mut row = self.chat.owner.clone();
        if let Some(entry) = self.chat.messages.get(self.current).filter(|m| m.role != "system") {
            row.message_id = Some(entry.id.clone());
            row.message_revision = Some(entry.revision.clone());
            let range = &self.ranges[self.part];
            if let Some(hit) = entry.hit.as_ref().filter(|hit| range.contains(&hit.start)) {
                row.match_text = Some(entry.text[hit.clone()].to_owned());
                row.match_offset = Some(entry.text[..hit.start].encode_utf16().count());
            }
        }
        row
    }

    fn show(&mut self, index: usize, part: Option<usize>, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some(message) = self.chat.messages.get(index) else { return; };
        if let Some(part) = part {
            if index != self.current || part >= self.ranges.len() { return; }
            self.part = part;
        } else {
            self.current = index;
            (self.ranges, self.part) = parts(message);
        }
        self.excerpt = None;
        let range = &self.ranges[self.part];
        let text = &message.text[range.clone()];
        self.field = None;
        if text.is_empty() { return; }
        let selected = message.hit.as_ref().filter(|hit|range.start <= hit.start && hit.end <= range.end)
            .map(|hit|hit.start - range.start..hit.end - range.start);
        let field = cx.new(|cx| {
            let mut input = TextareaState::new(w, cx).auto_grow(3, 9);
            input.set_value(text.to_owned(), w, cx);
            input.set_readonly(true, cx);
            if let Some(range) = selected { input.set_selected_range(range, cx); }
            input
        });
        if field.read(cx).value().as_ref() != text { return; }
        let owner = cx.weak_entity();
        self.field = Some(SourceReader::new(field, text, move |id, cx| {
            owner.upgrade().is_some_and(|view| {
                let view = view.read(cx);
                view.section == Section::Code && !view.closing && view.chat_library.visible
                    && view.chat_library.reading.as_ref().and_then(|r|r.field.as_ref())
                        .is_some_and(|field|field.owns(id))
            })
        }));
    }

    pub(super) fn render(
        &self, view: &OrdinaryStartupView, mut panel: Div, busy: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let serial = view.chat_library.generation;
        let owner = &self.chat.owner;
        let header = format!("{} · {} · {} · {}",
            owner.project_name, owner.title, if owner.archived { "Archived · read only" } else if self.paged { "Saved conversation · read only" } else { "Saved conversation" },
            match self.chat.coverage.as_deref() {
                Some("retained-legacy") => "Retained legacy history",
                Some("app-received") => "History received by the app",
                _ => "Coverage unknown",
            });
        panel = panel.child(div().id("ordinary.library.reader.heading").role(Role::Heading)
            .aria_label(header.clone()).child(header));
        if !self.trail.is_empty() {
            let names=self.trail.iter().rev().take(5).map(|row|row.title.as_str()).collect::<Vec<_>>();
            panel=panel.child(div().id("ordinary.library.reader.visited").role(Role::Status)
                .child(format!("Visited chats, most recent first: {}",names.join(" → "))));
        }
        if !view.chat_library.notice.is_empty() {
            panel = panel.child(div().id("ordinary.library.reader.status").role(Role::Status)
                .child(view.chat_library.notice.clone()));
        }
        if let Some(review) = &self.excerpt {
            return review.render(panel, serial, busy, cx);
        }
        let mut actions = div().flex().flex_wrap().gap_1();
        if let Some(previous) = self.trail.last() {
            let previous = previous.clone();
            actions = actions.child(Button::new("ordinary.library.reader.back")
                .label(format!("Back to {}", previous.title))
                .on_activate(busy, cx.listener(move |v, _, w, cx| {
                    if serial == v.chat_library.generation {
                        v.follow_library_link(previous.clone(), true, w, cx);
                    }
                })));
        }
        actions = actions.child(Button::new("ordinary.library.reader.leave")
            .label(if view.chat_library.selected.is_some() { "Back to chat options" } else { "Close reader" })
            .on_activate(busy, cx.listener(move |v, _, _, cx| {
                if serial != v.chat_library.generation || v.busy() { return; }
                if v.chat_library.selected.is_some() {
                    v.chat_library.reset_review();
                    v.chat_library.notice.clear();
                } else { v.chat_library.dismiss(); }
                cx.notify();
            })));
        if !owner.archived && !self.paged {
            let target = self.position();
            let offset = self.chat.messages.get(self.current)
                .map_or(0, |entry| body_offset(&entry.text, self.ranges[self.part].start));
            actions = actions.child(Button::new("ordinary.library.reader.open")
                .label("Open this chat").on_activate(busy, cx.listener(move |v, _, w, cx| {
                    if serial == v.chat_library.generation {
                        v.open_library_part(target.clone(), offset, w, cx);
                    }
                })));
        }
        panel = panel.child(actions);
        if self.chat.parent_unavailable { panel = panel.child("The saved parent link is unavailable."); }
        if self.chat.links_limited { panel = panel.child("Only some linked chats fit this review. Search the library for the others."); }
        if !self.paged && self.chat.links.is_empty() && !self.chat.parent_unavailable {
            panel = panel.child("No linked chats in this project.");
        }
        let jump = |id: String, label: String, index: Option<usize>, part: Option<usize>| {
            Button::new(SharedString::from(format!("ordinary.library.reader.{id}"))).label(label)
                .on_activate(busy || index.is_none(), cx.listener(move |v, _, w, cx| {
                    if serial != v.chat_library.generation || v.busy() { return; }
                    if let (Some(reader), Some(index)) = (&mut v.chat_library.reading, index) {
                        reader.show(index, part, w, cx);
                        cx.notify();
                    }
                }))
        };
        if self.chat.links.iter().any(|link| matches!(link.label.as_str(), "Native fork of" | "Saved fork of")) {
            panel = panel.child("Branch ancestry: open the parent at the saved fork point, then use Back to return to this chat. Missing fork points are not guessed.");
        }
        let mut links = div().flex().flex_wrap().gap_1();
        for (i, link) in self.chat.links.iter().enumerate().skip(self.links_page * LINKS).take(LINKS) {
            let target = link.target.clone();
            let suffix = if link.missing_cut { " · fork point unavailable" }
                else if target.message_id.is_some() { " · at fork point" } else { "" };
            let label = if target.message_id.is_some() && matches!(link.label.as_str(), "Native fork of" | "Saved fork of") {
                format!("Return to fork point in {}{}", target.title,
                    if target.archived { " · archived" } else { "" })
            } else {
                format!("{} · {}{}{suffix}", link.label, target.title,
                    if target.archived { " · archived" } else { "" })
            };
            links = links.child(Button::new(("ordinary.library.reader.link", i)).label(label)
                .on_activate(busy, cx.listener(move |v, _, w, cx| {
                    if serial == v.chat_library.generation { v.follow_library_link(target.clone(), false, w, cx); }
                })));
            if let Some(id) = &link.cut {
                let index = self.chat.messages.iter().position(|m| &m.id == id && m.role != "system");
                links = links.child(jump(format!("cut.{i}"), match index {
                    Some(n) => format!("Forked at message {}", n + 1),
                    None => "Fork point unavailable".into(),
                }, index, None));
            }
        }
        let pages = self.chat.links.len().div_ceil(LINKS);
        if pages > 1 {
            links = links.child(Button::new("ordinary.library.reader.more")
                .label(format!("More links · {} of {pages}", self.links_page + 1))
                .on_activate(busy, cx.listener(move |v, _, _, cx| {
                    if serial != v.chat_library.generation { return; }
                    if let Some(r) = &mut v.chat_library.reading {
                        r.links_page = (r.links_page + 1) % pages;
                        cx.notify();
                    }
                })));
        }
        panel = panel.child(links);
        let Some(message) = self.chat.messages.get(self.current) else {
            return panel.child("There are no retained messages for this chat.");
        };
        let total = self.chat.messages.len();
        let label = format!("{} · {} · {} · part {} of {}{}",
            message.role, if self.paged { "Saved message".into() } else { format!("message {} of {total}", self.current + 1) }, message.at.as_deref().unwrap_or("Date unavailable"),
            self.part + 1, self.ranges.len(), if message.truncated { " · original capture shortened" } else { "" });
        let mut controls = div().flex().flex_wrap().gap_1();
        if self.paged {
            panel = panel.child("Read-only message context. Previous and Next load one saved message at a time; the matching message can be reopened while it remains unchanged.");
            if let Some(origin) = self.match_origin.as_ref().filter(|row| row.message_id.is_some() && row.message_revision.is_some()) {
                let original = origin.clone();
                controls = controls.child(Button::new("ordinary.library.reader.return-match").label("Return to matching message")
                    .on_activate(busy || origin.message_id.as_deref() == Some(message.id.as_str()), cx.listener(move |v, _, w, cx| {
                        if serial != v.chat_library.generation { return; }
                        let current = v.chat_library.reading.as_ref().is_some_and(|reading| reading.paged
                            && reading.match_origin.as_ref().is_some_and(|row| same_match_origin(&original, row, &reading.chat.owner)));
                        if current { v.read_library_message_page(original.clone(), w, cx); }
                    })));
            }
            if let Some(hit) = message.hit.as_ref() {
                let offset = message.text[..hit.start].encode_utf16().count() as u64;
                for (id, label, forward) in [("ordinary.library.reader.match.previous", "Previous matching text", false),
                    ("ordinary.library.reader.match.next", "Next matching text", true)] {
                    let expected_id = message.id.clone(); let expected_revision = message.revision.clone();
                    controls = controls.child(Button::new(id).label(label).on_activate(busy,
                        cx.listener(move |view, _, w, cx| {
                            if serial == view.chat_library.generation {
                                view.find_library_match(&expected_id, &expected_revision, offset, forward, w, cx);
                            }
                        })));
                }
            }
            for (id, label, direction, enabled) in [
                ("ordinary.library.reader.page.older", "Previous saved message", -1, self.chat.older),
                ("ordinary.library.reader.page.newer", "Next saved message", 1, self.chat.newer),
            ] {
                let id_expected = message.id.clone();
                let revision = message.revision.clone();
                controls = controls.child(Button::new(id).label(label)
                    .on_activate(busy || !enabled, cx.listener(move |v, _, w, cx| {
                        if serial != v.chat_library.generation { return; }
                        v.move_library_message(&id_expected, &revision, direction, w, cx);
                    })));
            }
        } else {
            controls = controls.child(jump("first".into(), "First".into(), Some(0), None))
                .child(jump("previous".into(), "Previous message".into(), self.current.checked_sub(1), None))
                .child(jump("next".into(), "Next message".into(), (self.current + 1 < total).then_some(self.current + 1), None))
                .child(jump("last".into(), "Latest".into(), Some(total - 1), None));
        }
        if self.ranges.len() > 1 {
            controls = controls.child(jump("prev-part".into(), "Previous part".into(),
                (self.part > 0).then_some(self.current), self.part.checked_sub(1)))
                .child(jump("next-part".into(), "Next part".into(),
                    (self.part + 1 < self.ranges.len()).then_some(self.current), Some(self.part + 1)));
        }
        let hits: Vec<_> = self.chat.messages.iter().enumerate()
            .filter_map(|(index, m)|m.hit.is_some().then_some(index)).collect();
        if !hits.is_empty() {
            let prev = hits.iter().rev().find(|&&i|i < self.current).or(hits.last()).copied();
            let next = hits.iter().find(|&&i|i > self.current).or(hits.first()).copied();
            controls = controls.child(format!("{} matching messages", hits.len()))
                .child(jump("prev-hit".into(), "Previous match".into(), prev, None))
                .child(jump("next-hit".into(), "Next match".into(), next, None));
        }
        if let Some(index) = self.chat.index.filter(|&i| i != self.current) {
            controls = controls.child(jump("anchor".into(), "Return to original message".into(), Some(index), None));
        }
        if !owner.archived && !self.paged && matches!(message.role.as_str(), "user" | "assistant")
            && !message.text[self.ranges[self.part].clone()].trim().is_empty() && !message.text.contains('\0')
        {
            let at = (self.current, self.part);
            controls = controls.child(Button::new("ordinary.library.reader.excerpt")
                .label("Review excerpt for this chat’s draft…")
                .on_activate(busy || view.local_cli.connected_muse(), cx.listener(move |v, _, w, cx| {
                    v.review_library_excerpt(serial, at, w, cx);
                })));
        }
        if !owner.archived && !self.paged && message.role == "user" && !message.truncated
            && message.omitted_size.is_none() && !message.text.trim().is_empty() && !message.text.contains('\0') {
            let at=(self.current,self.part);
            controls=controls.child(Button::new("ordinary.library.reader.replay")
                .label("Review prompt for unsent draft…")
                .on_activate(busy || view.local_cli.connected_muse(),cx.listener(move|v,_,w,cx| {
                    v.review_library_replay(serial,at,w,cx);
                })));
        }
        panel = panel.child(controls).child(label.clone());
        if let Some(size) = &message.omitted_size {
            panel = panel.child(div().id("ordinary.library.reader.omitted-size").role(Role::Status)
                .child(format!("Saved message omitted because it exceeds the reader size limit ({} text bytes, {} metadata bytes). Use Previous or Next saved message to continue.",
                    size.text_bytes, size.metadata_bytes)));
        } else if message.text.is_empty() {
            panel = panel.child("No saved message text.");
        } else if let Some(field) = &self.field {
            panel = panel.child(field.render(label));
        } else {
            panel = panel.child(message.text[self.ranges[self.part].clone()].to_owned());
        }
        for description in &message.attachments { panel = panel.child(description.clone()); }
        if message.unverified { panel = panel.child("Some attachment details could not be verified."); }
        panel
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn read_current_links(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat_library.is_open() { return; }
        let Some(owner) = self.selected.clone() else { return; };
        let Some(task) = owner.task_id else { return; };
        self.load_library_reader(owner.project_id, task, None, Vec::new(), None, None, w, cx);
    }

    pub(in crate::ordinary_startup_view) fn read_archived_activity(
        &mut self, project: String, task: String, title: String, updated_at: String,
        w: &mut Window, cx: &mut Context<Self>,
    ) -> Option<u64> {
        if self.busy() || self.closing || self.section != Section::Code
            || self.chat_library.removal.is_some() { return None; }
        self.chat_library.dismiss();
        let row = Row {
            id: task, project_id: project, title, updated_at, archived: true,
            project_name: String::new(), pinned: false, snippet: String::new(),
            deletion_revision: None, message_id: None, message_revision: None,
            match_text: None, match_offset: None,
        };
        self.read_library_result(row, w, cx);
        Some(self.chat_library.generation)
    }

    pub(in crate::ordinary_startup_view) fn opened_archived_activity(
        &self, project: &str, task: &str, generation: u64,
    ) -> bool {
        self.chat_library.visible && self.chat_library.generation == generation
            && self.chat_library.reading.as_ref().is_some_and(|reader| {
                let owner = &reader.chat.owner;
                owner.archived && owner.id == task && owner.project_id == project
            })
    }

    pub(super) fn read_library_result(&mut self, row: Row, w: &mut Window, cx: &mut Context<Self>) {
        self.load_library_reader(row.project_id.clone(), row.id.clone(), Some(row), Vec::new(), None, None, w, cx);
    }

    pub(super) fn read_library_message_page(&mut self, row: Row, w: &mut Window, cx: &mut Context<Self>) {
        let origin = row.message_id.as_ref().zip(row.message_revision.as_ref()).map(|_| row.clone());
        self.load_library_reader(row.project_id.clone(), row.id.clone(), Some(row), Vec::new(), Some(0), origin, w, cx);
    }

    fn move_library_message(&mut self, id: &str, revision: &str, direction: i8,
        w: &mut Window, cx: &mut Context<Self>) {
        let Some(reading) = &self.chat_library.reading else { return };
        if !reading.paged || !reading.chat.messages.first().is_some_and(|m| m.id == id && m.revision == revision)
            || !(direction == -1 && reading.chat.older || direction == 1 && reading.chat.newer)
        { return; }
        let mut row = reading.chat.owner.clone();
        row.message_id = Some(id.to_owned());
        row.message_revision = Some(revision.to_owned());
        let origin = reading.match_origin.clone();
        self.load_library_reader(row.project_id.clone(), row.id.clone(), Some(row), Vec::new(),
            Some(direction), origin, w, cx);
    }

    fn find_library_match(&mut self, id: &str, revision: &str, offset: u64, forward: bool,
        w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.closing || self.section != Section::Code || !self.chat_library.visible { return; }
        let Some(reading) = self.chat_library.reading.as_ref().filter(|r| r.paged) else { return; };
        let Some(message) = reading.chat.messages.first().filter(|m| m.id == id && m.revision == revision) else { return; };
        if message.hit.as_ref().is_none_or(|range| message.text[..range.start].encode_utf16().count() as u64 != offset) { return; }
        let Some(query) = self.chat_library.matches.as_ref().map(|m| m.query.clone()).filter(|q| LiteralQuery::new(q).is_some()) else { return; };
        let row = reading.chat.owner.clone(); let origin = reading.match_origin.clone();
        let expected_id = id.to_owned(); let expected_revision = revision.to_owned();
        let serial = self.chat_library.generation; let selection = self.selected.clone();
        let profile = self.saved.profile.clone(); let original_profile = profile.clone();
        let generation = self.saved.generation.clone();
        let search_query = query.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()).to_owned();
        let token = self.chat_library.begin_reader();
        let search = cx.background_executor().spawn(async move {
            OrdinarySavedRelations::find_linked_history(profile, &row.project_id, &row.id,
                (&row.updated_at, row.archived), (&expected_id, &expected_revision, offset), &search_query,
                forward, Instant::now() + Duration::from_secs(8)).ok().map(|value| (row, expected_id, expected_revision, value))
        });
        cx.spawn_in(w, async move |view,cx| {
            let result = search.await;
            let _ = view.update_in(cx, |view,w,cx| {
                if !view.chat_library.finish_reader(token) { return; }
                if serial != view.chat_library.generation || !view.chat_library.visible || view.closing
                    || view.section != Section::Code || view.selected != selection
                    || !Arc::ptr_eq(&view.saved.profile, &original_profile) || view.saved.generation != generation
                    || view.chat_library.matches.as_ref().is_none_or(|m| m.query != query) { cx.notify(); return; }
                let Some((mut row, old_id, old_revision, result)) = result else {
                    view.chat_library.notice = "Search incomplete. The saved chat changed or exceeded the read limit. Reopen the result to retry. No continuation was saved.".into(); cx.notify(); return;
                };
                if !view.chat_library.reading.as_ref().is_some_and(|r| r.paged && r.chat.owner.id == row.id
                    && r.chat.owner.project_id == row.project_id && r.chat.owner.updated_at == row.updated_at
                    && r.chat.owner.archived == row.archived && r.chat.messages.first().is_some_and(|m|
                        m.id == old_id && m.revision == old_revision && m.hit.as_ref().is_some_and(|range|
                            m.text[..range.start].encode_utf16().count() as u64 == offset))) { return; }
                let (Some(id), Some(revision), Some(start)) = (result["hit"]["messageId"].as_str(),
                    result["messageRevision"].as_str(), result["hit"]["offset"].as_u64()) else {
                    view.chat_library.notice = if result["hit"].is_null() {
                        "No further match in searchable retained text. Earlier captures may be incomplete."
                    } else { "The matching message could not be verified. Reopen the result to retry." }.into(); cx.notify(); return;
                };
                let Ok(start) = usize::try_from(start) else { return; };
                row.message_id = Some(id.to_owned()); row.message_revision = Some(revision.to_owned());
                row.match_offset = Some(start); row.match_text = Some(query.clone());
                view.load_library_reader(row.project_id.clone(), row.id.clone(), Some(row), Vec::new(), Some(0), origin, w, cx);
            });
        }).detach();
        cx.notify();
    }

    fn follow_library_link(&mut self, row: Row, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(reading) = &self.chat_library.reading else { return; };
        let mut trail = reading.trail.clone();
        if back { trail.pop(); } else {
            if trail.len() == 32 { trail.remove(0); }
            trail.push(reading.position());
        }
        self.load_library_reader(row.project_id.clone(), row.id.clone(), Some(row), trail, None, None, w, cx);
    }

    fn load_library_reader(
        &mut self, project: String, task: String, expected: Option<Row>, trail: Vec<Row>, page: Option<i8>,
        match_origin: Option<Row>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.busy() || self.closing || self.section != Section::Code || self.chat_library.removal.is_some() {
            return;
        }
        let previous = self.selected.clone();
        let profile = self.saved.profile.clone();
        let original_profile = profile.clone();
        let workspace_generation = self.saved.generation.clone();
        let query = self.chat_library.matches.as_ref().map(|m|m.query.clone()).unwrap_or_default();
        self.chat_library.generation = self.chat_library.generation.wrapping_add(1);
        let serial = self.chat_library.generation;
        self.chat_library.visible = true;
        self.chat_library.notice = "Reading saved messages and links…".into();
        let token = self.chat_library.begin_reader();
        let job = cx.background_executor().spawn(async move {
            let expected = expected.as_ref();
            let anchor = match expected.filter(|row|row.message_id.is_some()) {
                Some(row) => Some((row.message_id.as_deref()?, row.message_revision.as_deref()?)),
                None => None,
            };
            let deadline = Instant::now() + Duration::from_secs(8);
            let raw = if let Some(direction) = page {
                let row = expected?;
                OrdinarySavedRelations::read_linked_history_page(
                    profile, &project, &task, (row.updated_at.as_str(), row.archived), anchor, direction, deadline)
            } else {
                OrdinarySavedRelations::read_linked_history(
                    profile, &project, &task, expected.map(|row|(row.updated_at.as_str(), row.archived)),
                    anchor, deadline)
            }.ok()?;
            let mut transcript: Transcript = serde_json::from_value(raw).ok()?;
            if transcript.owner.id != task || transcript.owner.project_id != project
                || expected.is_some_and(|row|row.title != transcript.owner.title
                    || row.updated_at != transcript.owner.updated_at || row.archived != transcript.owner.archived)
                || transcript.messages.iter().any(|entry| entry.omitted_size.as_ref().is_some_and(|size|
                    page.is_none() || !entry.text.is_empty() || !entry.attachments.is_empty()
                    || entry.at.is_some() || entry.truncated || entry.unverified
                    || size.text_bytes == 0 && size.metadata_bytes == 0))
                || page.is_some() && (transcript.messages.len() > 1 || !transcript.links.is_empty())
                || (page.is_none() || page == Some(0)) && anchor.is_some_and(|(id, rev)|transcript.index.and_then(|i|transcript.messages.get(i))
                    .is_none_or(|m| m.id != id || m.revision != rev))
            { return None; }
            let query = query.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace());
            if let Some(needle) = LiteralQuery::new(query) {
                for entry in &mut transcript.messages {
                    if Instant::now() >= deadline { return None; }
                    if entry.role != "system" {
                        entry.hit = if expected.is_some_and(|row| row.message_id.as_deref() == Some(entry.id.as_str()) && row.match_offset.is_some()) {
                            exact_hit(&entry.text, &needle, expected.and_then(|row| row.match_offset).unwrap())
                        } else { hit(&entry.text, &needle) };
                    }
                }
            }
            // A reported match must still exist at its exact UTF-16 offset
            // in the verified message. Never silently open a different match.
            if let Some(row) = expected.filter(|row| row.match_offset.is_some() && row.message_id.is_some()) {
                if transcript.messages.iter().find(|entry| Some(entry.id.as_str()) == row.message_id.as_deref())
                    .is_none_or(|entry| entry.hit.is_none()) { return None; }
            }
            Some(transcript)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                if !view.chat_library.finish_reader(token) { return; }
                if serial != view.chat_library.generation || !view.chat_library.visible
                    || previous != view.selected || view.section != Section::Code || view.closing
                    || !Arc::ptr_eq(&original_profile, &view.saved.profile) || view.saved.generation != workspace_generation
                { cx.notify(); return; }
                if let Some(chat) = result {
                    let current = chat.index.unwrap_or_else(|| chat.messages.len().saturating_sub(1));
                    let mut reader = Reading {
                        chat, trail, current, part: 0, links_page: 0, field: None, excerpt: None, ranges: Vec::new(), paged: page.is_some(), match_origin,
                    };
                    reader.show(current, None, w, cx);
                    view.chat_library.reading = Some(reader);
                    view.chat_library.notice.clear();
                } else {
                    view.chat_library.notice = if page.is_some() {
                        "The saved message changed or could not be verified. Search again to refresh the result."
                    } else {
                        "The chat or message changed, is unavailable, or exceeds the reader limit of 25,000 messages and 24 MiB. Try Read saved messages one at a time, or refresh the result."
                    }.into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn return_to_match_requires_exact_chat_revision_and_match_scope() {
    let original = Row { id:"task".into(), project_id:"project".into(), updated_at:"v1".into(),
        message_id:Some("message".into()), message_revision:Some("r1".into()),
        match_text:Some("hit".into()), match_offset:Some(4), title:"Chat".into(),
        project_name:"Project".into(), snippet:String::new(), pinned:false, archived:false, deletion_revision:None };
    let owner = original.clone();
    assert!(same_match_origin(&original, &original, &owner));
    let mut changed = original.clone(); changed.message_revision = Some("r2".into());
    assert!(!same_match_origin(&original, &changed, &owner));
    changed = original.clone(); changed.match_offset = Some(5);
    assert!(!same_match_origin(&original, &changed, &owner));
    changed = owner.clone(); changed.project_id = "other".into();
    assert!(!same_match_origin(&original, &original, &changed));
    changed = owner.clone(); changed.updated_at = "v2".into();
    assert!(!same_match_origin(&original, &original, &changed));
    changed = owner.clone(); changed.archived = true;
    assert!(!same_match_origin(&original, &original, &changed));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn exact_match_uses_utf16_offsets_and_rejects_stale_position() {
    let query = LiteralQuery::new("hit").unwrap();
    let text = "🌙 hit and HIT";
    assert_eq!(&text[exact_hit(text, &query, 3).unwrap()], "hit");
    assert_eq!(&text[exact_hit(text, &query, 11).unwrap()], "HIT");
    assert!(exact_hit(text, &query, 4).is_none());
}
