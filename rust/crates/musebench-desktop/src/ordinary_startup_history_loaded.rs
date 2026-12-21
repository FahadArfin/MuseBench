//! Searching already loaded messages never requests a history page or
//! changes the saved reader's source offset. Cache one count per row, not
//! one allocation per occurrence of a common term.
use super::*;
use gpui_kit::{HighlightStyle, ListOffset, StyledText};
use musebench_core::history_find::LiteralQuery;

#[derive(Clone)]
pub(super) struct Loaded {
    basis: std::sync::Arc<[ScanRow]>,
    counts: Vec<usize>,
    total: usize,
    ordinal: usize,
    wrapped: bool,
    selected: Option<Match>,
}

#[derive(Clone)]
struct Match {
    row: usize,
    id: String,
    revision: String,
    part: usize,
    start: usize,
    snippet: String,
    highlight: std::ops::Range<usize>,
}

// A bounded, immutable scan input; equality also checks displayed text,
// because a message can retain its revision while its displayed part changes.
#[derive(Clone, PartialEq, Eq)]
struct ScanRow {
    id: String,
    revision: String,
    part: usize,
    role: String,
    body: String,
}
fn snapshot(rows: &[saved_history::Message]) -> Option<std::sync::Arc<[ScanRow]>> {
    if rows.len() > 600 {
        return None;
    }
    let mut bytes = 0usize;
    rows.iter()
        .map(|row| {
            bytes = bytes.checked_add(row.loaded_body().len())?;
            if bytes > 8 * 1024 * 1024 {
                return None;
            }
            Some(ScanRow {
                id: row.id.clone(),
                revision: row.response_revision().to_owned(),
                part: row.loaded_offset(),
                role: row.role.clone(),
                body: row.loaded_body().to_owned(),
            })
        })
        .collect()
}
fn snapshot_current(snapshot: &[ScanRow], rows: &[saved_history::Message]) -> bool {
    snapshot.len() == rows.len()
        && snapshot.iter().zip(rows).all(|(a, b)| {
            a.id == b.id
                && a.revision == b.response_revision()
                && a.part == b.loaded_offset()
                && a.role == b.role
                && a.body == b.loaded_body()
        })
}

fn excerpt(body: &str, offset: usize, length: usize) -> Option<(String, std::ops::Range<usize>)> {
    let bytes = |units: usize| {
        let mut position = 0;
        for (index, ch) in body.char_indices() {
            if position == units {
                return Some(index);
            }
            position += ch.len_utf16();
        }
        (position == units).then_some(body.len())
    };
    let start = bytes(offset)?;
    let end = bytes(offset.checked_add(length)?)?;
    let left = body[..start]
        .char_indices()
        .rev()
        .nth(79)
        .map_or(0, |(i, _)| i);
    let right = body[end..]
        .char_indices()
        .nth(100)
        .map_or(body.len(), |(i, _)| end + i);
    let mut snippet = String::new();
    if left > 0 {
        snippet.push('…');
    }
    snippet.push_str(&body[left..start]);
    let begin = snippet.len();
    snippet.push_str(&body[start..end]);
    let range = begin..snippet.len();
    snippet.push_str(&body[end..right]);
    if right < body.len() {
        snippet.push('…');
    }
    Some((snippet, range))
}

impl Loaded {
    fn scan(rows: &std::sync::Arc<[ScanRow]>, query: &LiteralQuery) -> Self {
        let counts: Vec<_> = rows
            .iter()
            .map(|row| {
                if matches!(row.role.as_str(), "assistant" | "user") {
                    query.count(&row.body)
                } else {
                    0
                }
            })
            .collect();
        Self {
            basis: rows.clone(),
            total: counts.iter().sum(),
            counts,
            ordinal: 0,
            wrapped: false,
            selected: None,
        }
    }

    fn advance(&mut self, forward: bool, rows: &[ScanRow], query: &LiteralQuery) -> Option<usize> {
        if self.total == 0 {
            return None;
        }
        self.wrapped = self.selected.is_some()
            && if forward {
                self.ordinal + 1 == self.total
            } else {
                self.ordinal == 0
            };
        self.ordinal = match (self.selected.is_some(), forward) {
            (false, true) => 0,
            (false, false) => self.total - 1,
            (true, true) => (self.ordinal + 1) % self.total,
            (true, false) => (self.ordinal + self.total - 1) % self.total,
        };
        let mut index = self.ordinal;
        for (row, &count) in self.counts.iter().enumerate() {
            if index >= count {
                index -= count;
                continue;
            }
            let message = rows.get(row)?;
            let body = message.body.as_str();
            let (start, length) = query.occurrence(body, index)?;
            let (snippet, highlight) = excerpt(body, start, length)?;
            self.selected = Some(Match {
                row,
                id: message.id.clone(),
                revision: message.revision.clone(),
                part: message.part,
                start,
                snippet,
                highlight,
            });
            return Some(row);
        }
        None
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn reset_loaded_match(&mut self) {
        self.history_tools.loaded_scan_serial =
            self.history_tools.loaded_scan_serial.wrapping_add(1);
        self.history_tools.loaded_scanning = false;
        if let Some(result) = self.history_tools.loaded.take() {
            if let Some(hit) = result.selected.filter(|hit| hit.row < self.messages.len()) {
                self.history_viewport
                    .state
                    .remeasure_items(hit.row..hit.row + 1);
            }
        }
    }

    fn current_loaded(&self) -> Option<&Loaded> {
        let tools = &self.history_tools;
        let result = tools.loaded.as_ref()?;
        if !tools.visible
            || !tools.loaded_scope
            || self.history_owner()?.ne(tools.owner.as_ref()?)
            || tools.generation
                != self
                    .local_cli
                    .history_peer()
                    .map(|(p, _)| p.opened().command_id.clone())
            || result.counts.len() != self.messages.len()
        {
            return None;
        }
        Some(result)
    }

    pub(super) fn find_loaded_message(
        &mut self,
        forward: bool,
        owner: Selection,
        query: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.history_tools.loaded_scanning {
            return;
        }
        let Some(literal) = LiteralQuery::new(&query) else {
            return;
        };
        // Reuse the immutable text for Find Next. Copying every message on the
        // foreground thread for each result defeats the background scan.
        let previous = self
            .current_loaded()
            .filter(|data| {
                self.history_tools.query == query && snapshot_current(&data.basis, &self.messages)
            })
            .cloned();
        let rows = if let Some(data) = &previous {
            data.basis.clone()
        } else {
            self.reset_loaded_match();
            let Some(rows) = snapshot(&self.messages) else {
                self.history_tools.notice = "Loaded history exceeds the search limit.".into();
                cx.notify();
                return;
            };
            rows
        };
        let generation = self
            .local_cli
            .history_peer()
            .map(|(p, _)| p.opened().command_id.clone());
        let profile = self.saved.profile.clone();
        let scroll = find_keys::reading_state(&self.history_viewport.state);
        let tools = &mut self.history_tools;
        tools.owner = Some(owner.clone());
        tools.generation = generation.clone();
        tools.query = query.clone();
        tools.loaded_scan_serial = tools.loaded_scan_serial.wrapping_add(1);
        let serial = tools.loaded_scan_serial;
        tools.loaded_scanning = true;
        tools.notice.clear();
        let task = cx.background_executor().spawn(async move {
            let mut data = previous.unwrap_or_else(|| Loaded::scan(&rows, &literal));
            let target = data.advance(forward, &rows, &literal);
            (rows, data, target)
        });
        cx.spawn_in(w, async move |view, cx| {
            let (rows, data, target) = task.await;
            let _ = view.update(cx, |this, cx| {
                let current = this.history_tools.loaded_scan_serial == serial
                    && this.section == Section::Code
                    && !this.closing
                    && this.history_tools.visible
                    && this.history_tools.loaded_scope
                    && !this.history_tools.share_private()
                    && !this.history_tools.dataset_private()
                    && this.history_tools.archive.is_none()
                    && this.history_tools.recall.is_none()
                    && !this.session_browser_open()
                    && this.history_owner().as_ref() == Some(&owner)
                    && this.history_tools.field_owner.as_ref() == Some(&owner)
                    && this
                        .local_cli
                        .history_peer()
                        .map(|(p, _)| p.opened().command_id.clone())
                        == generation
                    && std::sync::Arc::ptr_eq(&profile, &this.saved.profile)
                    && this.history_tools.input.read(cx).value().as_ref() == query
                    && snapshot_current(&rows, &this.messages);
                if !current {
                    if this.history_tools.loaded_scan_serial == serial {
                        this.history_tools.loaded_scanning = false;
                        cx.notify();
                    }
                    return;
                }
                this.history_tools.loaded_scanning = false;
                if find_keys::reading_state(&this.history_viewport.state) != scroll {
                    this.history_tools.notice =
                        "Reading position kept. Search again to navigate.".into();
                    cx.notify();
                    return;
                }
                if let Some(hit) = this
                    .history_tools
                    .loaded
                    .as_ref()
                    .and_then(|data| data.selected.as_ref())
                {
                    this.history_viewport
                        .state
                        .remeasure_items(hit.row..hit.row + 1);
                }
                this.history_tools.loaded = Some(data);
                if let Some(row) = target {
                    this.history_viewport.state.remeasure_items(row..row + 1);
                    this.history_viewport.state.scroll_to(ListOffset {
                        item_ix: row,
                        offset_in_item: px(0.),
                    });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn loaded_reader_hit(
        &self,
        message: &saved_history::Message,
    ) -> Option<(usize, String)> {
        let hit = self.current_loaded()?.selected.as_ref()?;
        if message.id != hit.id
            || message.response_revision() != hit.revision
            || message.loaded_offset() != hit.part
        {
            return None;
        }
        // Select the original spelling, including any case-fold expansion.
        Some((
            hit.start,
            hit.snippet.get(hit.highlight.clone())?.to_owned(),
        ))
    }

    pub(in crate::ordinary_startup_view) fn loaded_match_banner(
        &self,
        message: &saved_history::Message,
    ) -> Option<AnyElement> {
        let data = self.current_loaded()?;
        let hit = data.selected.as_ref()?;
        if message.id != hit.id
            || message.response_revision() != hit.revision
            || message.loaded_offset() != hit.part
        {
            return None;
        }
        let heading = format!("Match {} of {}", data.ordinal + 1, data.total);
        let style = HighlightStyle {
            color: Some(rgb(0x201500).into()),
            background_color: Some(rgb(0xffdb73).into()),
            ..Default::default()
        };
        let snippet =
            StyledText::new(hit.snippet.clone()).with_highlights([(hit.highlight.clone(), style)]);
        let label = format!("{heading} · {}", hit.snippet);
        Some(
            div()
                .id("ordinary.history.loaded.match")
                .role(Role::Group)
                .aria_label(label)
                .flex()
                .flex_col()
                .p_2()
                .child(heading)
                .child(snippet)
                .into_any_element(),
        )
    }

    pub(super) fn loaded_status(&self) -> String {
        if self.history_tools.loaded_scanning {
            return "Searching loaded messages…".into();
        }
        if !self.history_tools.notice.is_empty() {
            return self.history_tools.notice.clone();
        }
        match self.current_loaded() {
            Some(data) if data.total == 0 => "No matches in the loaded message parts.".into(),
            Some(data) => format!("Match {} of {} in {} loaded messages{}", data.ordinal+1, data.total,
                data.counts.len(), if data.wrapped { " \u{b7} wrapped" } else { "" }),
            None => "Search loaded prompt and reply text. Choose saved history for unloaded messages and parts.".into(),
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn loaded_matches_wrap_across_displayed_parts_and_preserve_utf16_ranges() {
    let row = |id: &str, role: &str, body: &str| -> saved_history::Message {
        serde_json::from_value(serde_json::json!({
            "id":id, "role":role, "text":"hidden raw text", "displayText":body,
            "revision":"v", "textLength":body.encode_utf16().count(), "offset":0
        }))
        .unwrap()
    };
    let rows = [
        row("a", "user", "🌙İstanbul it"),
        row("b", "system", "ignore"),
        row("c", "assistant", "Hi"),
    ];
    let rows = snapshot(&rows).unwrap();
    let literal = LiteralQuery::new("i").unwrap();
    let mut search = Loaded::scan(&rows, &literal);
    assert_eq!(search.total, 3);
    assert_eq!(search.advance(false, &rows, &literal), Some(2));
    assert!(!search.wrapped);
    assert_eq!(search.advance(true, &rows, &literal), Some(0));
    assert!(search.wrapped);
    assert_eq!(search.advance(false, &rows, &literal), Some(2));
    assert!(search.wrapped);
    assert_eq!(search.advance(true, &rows, &literal), Some(0));
    let selected = search.selected.as_ref().unwrap();
    assert_eq!(selected.start, 2);
    assert_eq!(&selected.snippet[selected.highlight.clone()], "İ");
    assert_eq!(search.advance(true, &rows, &literal), Some(0));
    assert_eq!(search.ordinal, 1);
    assert_eq!(search.advance(true, &rows, &literal), Some(2));
    assert_eq!(
        Loaded::scan(&rows, &LiteralQuery::new("hidden").unwrap()).total,
        0
    );
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn loaded_scan_snapshot_rejects_changed_text_revision_and_part() {
    let row = |text: &str, revision: &str, offset: usize| -> saved_history::Message {
        serde_json::from_value(serde_json::json!({"id":"m","role":"user","text":text,
            "revision":revision,"textLength":100,"offset":offset}))
        .unwrap()
    };
    let rows = [row("original", "a", 0)];
    let captured = snapshot(&rows).unwrap();
    assert!(snapshot_current(&captured, &rows));
    assert!(!snapshot_current(&captured, &[row("changed", "a", 0)]));
    assert!(!snapshot_current(&captured, &[row("original", "b", 0)]));
    assert!(!snapshot_current(&captured, &[row("original", "a", 1)]));
    assert!(!snapshot_current(&captured, &[]));
}
