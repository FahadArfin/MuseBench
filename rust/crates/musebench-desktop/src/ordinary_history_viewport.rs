use super::{Message, Selection};
use gpui_kit::{FollowMode, ListAlignment, ListOffset, ListState, Pixels, px};
use std::{collections::VecDeque, time::{Duration, Instant}};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ReadingPosition {
    pub message_id: String,
    pub revision: String,
    pub body_offset: usize,
    pub matched: Option<(usize, String)>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Bookmark {
    pub id: String,
    pub offset: Pixels,
    pub top_layout: Option<[u8; 32]>,
    pub position: Option<ReadingPosition>,
}

pub(super) struct HistoryViewport {
    pub state: ListState,
    owner: Option<Selection>,
    ids: Vec<String>,
    positions: Vec<(usize, ReadingPosition)>,
    layouts: Vec<Option<[u8; 32]>>,
    parked: VecDeque<(Selection, Bookmark)>,
    paused: bool,
    live_rows: usize,
    live_bytes: usize,
    waiting_for_chat: bool,
    entered_at: Option<Instant>,
    read_epoch: u64,
}
impl HistoryViewport {
    pub(super) fn new() -> Self {
        Self {
            state: ListState::new(0, ListAlignment::Top, px(240.)),
            owner: None,
            ids: Vec::new(),
            positions: Vec::new(),
            layouts: Vec::new(),
            parked: VecDeque::new(),
            paused: false,
            live_rows: 0,
            live_bytes: 0,
            waiting_for_chat: false,
            entered_at: None,
            read_epoch: 0,
        }
    }
    pub(super) fn current_anchor(&self) -> Option<Bookmark> {
        if self.state.is_following_tail() {
            return None;
        }
        let pos = self.state.logical_scroll_top();
        // GPUI backfills the top of a viewport when a short last part
        // leaves spare space. Its body and the top pixel can belong to
        // different rows. Keep both without retaining offscreen messages.
        // Most pages have no multipart or search positions at all.
        let position = self.positions.iter().find_map(|(i, part)| {
            (*i == pos.item_ix || (*i > pos.item_ix && self.state.item_is_below_viewport(*i) == Some(false)))
                .then_some(part)
        });
        Some(Bookmark {
            id: self.ids.get(pos.item_ix)?.clone(),
            offset: pos.offset_in_item,
            top_layout: *self.layouts.get(pos.item_ix)?,
            position: position.cloned(),
        })
    }
    pub(super) fn select(&mut self, selection: &Option<Selection>) -> Option<Bookmark> {
        if self.owner == *selection {
            return None;
        }
        if let Some(owner) = self.owner.take() {
            self.parked.retain(|(key, _)| *key != owner);
            if let Some(anchor) = self.current_anchor() {
                self.parked.push_back((owner, anchor));
                if self.parked.len() > 16 {
                    self.parked.pop_front();
                }
            }
        }
        self.ids.clear();
        self.positions.clear();
        self.layouts.clear();
        self.paused = false;
        self.state.reset(0);
        self.live_rows = 0;
        self.live_bytes = 0;
        self.waiting_for_chat = selection.as_ref().is_some_and(|s| s.task_id.is_some());
        self.entered_at = None;
        self.begin_read();
        self.owner = selection.clone();
        let index = self
            .parked
            .iter()
            .position(|(key, _)| Some(key) == selection.as_ref())?;
        self.parked.remove(index).map(|(_, anchor)| anchor)
    }
    pub(super) fn begin_read(&mut self) -> u64 {
        self.read_epoch = self.read_epoch.wrapping_add(1);
        self.read_epoch
    }

    pub(super) fn current_read(&self, epoch: u64) -> bool {
        self.read_epoch == epoch
    }

    // Only the incoming conversation moves. Never replay on streaming updates,
    // reflow, focus changes, paging, or while restoring a reading position.
    pub(super) fn entrance(&mut self, now: Instant, enabled: bool) -> Option<f32> {
        let start = self.entered_at?;
        let elapsed = now.saturating_duration_since(start);
        let duration = Duration::from_millis(135);
        if !enabled || elapsed >= duration {
            self.entered_at = None;
            return None;
        }
        Some((1. - elapsed.as_secs_f32() / duration.as_secs_f32()).powi(3))
    }

    // A question and a short initial response can fit in one viewport.
    // GPUI Tail would immediately re-arm in that case, before the reply grows.
    pub(super) fn set_reading_pause(&mut self, pause: bool) {
        self.paused = pause;
        self.state.set_follow_mode(if pause { FollowMode::Normal } else { FollowMode::Tail });
    }

    /// Ephemeral tail slots have no message IDs and are never bookmarks.
    /// Only the current page changes height while the model streams.
    pub(super) fn sync_live_rows(&mut self, rows: usize, bytes: usize) {
        let old = self.live_rows;
        let base = self.ids.len();
        if old != rows {
            self.state.splice(base + old.min(rows)..base + old, rows.saturating_sub(old));
            self.live_rows = rows;
        }
        if rows > 0 && (bytes != self.live_bytes || old != rows) {
            let from = old.min(rows).saturating_sub(1);
            self.state.remeasure_items(base + from..base + rows);
        }
        self.live_bytes = bytes;
    }

    pub(super) fn apply(
        &mut self,
        messages: &[Message],
        anchor: Option<Bookmark>,
        follow: bool,
        at_live_edge: bool,
    ) {
        self.apply_page(messages, anchor, follow, at_live_edge, false);
    }

    pub(super) fn apply_page(
        &mut self,
        messages: &[Message],
        anchor: Option<Bookmark>,
        follow: bool,
        at_live_edge: bool,
        extending: bool,
    ) {
        if std::mem::take(&mut self.waiting_for_chat) && follow && anchor.is_none() {
            self.entered_at = Some(Instant::now());
        }
        self.sync_live_rows(0, 0);
        let old_count = self.ids.len();
        let count = messages.len();
        let prefix = self.ids.iter().zip(messages)
            .take_while(|(id, row)| *id == &row.id).count();
        let suffix = self.ids.iter().rev().zip(messages.iter().rev())
            .take(old_count.min(count) - prefix)
            .take_while(|(id, row)| *id == &row.id).count();

        // A full window can simultaneously add a page and evict the opposite end.
        // Preserve the cached variable heights for the common run in the middle.
        let overlap = if prefix == 0 && suffix == 0 {
            messages.first()
                .and_then(|first| self.ids.iter().position(|id| id == &first.id))
                .map(|old| (old, 0))
                .or_else(|| self.ids.first()
                    .and_then(|first| messages.iter().position(|row| &row.id == first))
                    .map(|new| (0, new)))
        } else {
            None
        };
        let (old, new, same) = if let Some((old, new)) = overlap {
            let same = self.ids[old..].iter().zip(&messages[new..])
                .take_while(|(id, row)| *id == &row.id).count();
            self.state.splice(old + same..old_count, count - new - same);
            self.state.splice(0..old, new);
            (old, new, same)
        } else {
            if prefix + suffix != old_count || prefix + suffix != count {
                self.state.splice(prefix..old_count - suffix, count - prefix - suffix);
            }
            if prefix >= suffix { (0, 0, prefix) }
            else { (old_count - suffix, count - suffix, suffix) }
        };

        // Only Before/After extend the same in-memory rows. A replacement page
        // can carry new bodies under the same IDs and must be fingerprinted anew.
        self.layouts.resize(old_count.max(count), None);
        if extending && same != 0 {
            self.layouts.copy_within(old..old + same, new);
        }
        self.layouts.truncate(count);
        self.ids.resize_with(count, String::new);
        self.positions.clear();
        let mut bytes = Vec::new();
        for (index, row) in messages.iter().enumerate() {
            if self.ids[index] != row.id {
                self.ids[index].clone_from(&row.id);
            }
            if let Some(part) = row.reading_position() {
                self.positions.push((index, part));
            }
            // Helpful feedback can change without replacing the body. Dynamic
            // previews and attachments never have a reusable layout identity.
            if !extending || !(new..new + same).contains(&index)
                || row.is_helpful().is_some() || self.layouts[index].is_none()
            {
                self.layouts[index] = row.row_layout_identity_in(&mut bytes);
            }
        }
        if follow {
            self.set_reading_pause(false);
        } else {
            self.state.set_follow_mode(if at_live_edge && !self.paused {
                FollowMode::Tail
            } else {
                FollowMode::Normal
            });
            if let Some((index, offset)) = anchor.and_then(|point| {
                self.ids
                    .iter()
                    .position(|id| id == &point.id)
                    .map(|index| (index, point.offset))
            }) {
                self.state.scroll_to(ListOffset {
                    item_ix: index,
                    offset_in_item: offset,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        AppContext, AvailableSpace, Context, IntoElement, Render, Styled, TestAppContext,
        VisualTestContext, Window, div, list, point, size,
    };
    use std::{cell::RefCell, collections::BTreeSet, rc::Rc};
    struct DrawnHistory {
        state: ListState,
        first_id: usize,
        rendered: Rc<RefCell<BTreeSet<usize>>>,
    }
    impl Render for DrawnHistory {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rows = self.rendered.clone();
            let first_id = self.first_id;
            list(self.state.clone(), move |index, _, _| {
                rows.borrow_mut().insert(index);
                div()
                    .w_full()
                    .h(px(28. + ((first_id + index) % 9) as f32 * 14.))
                    .into_any_element()
            })
            .size_full()
        }
    }
    fn draw(
        state: &ListState,
        first_id: usize,
        width: f32,
        cx: &mut VisualTestContext,
    ) -> BTreeSet<usize> {
        let rendered = Rc::new(RefCell::new(BTreeSet::new()));
        let rows = rendered.clone();
        let state = state.clone();
        cx.draw(
            point(px(0.), px(0.)),
            size(
                AvailableSpace::Definite(px(width)),
                AvailableSpace::Definite(px(300.)),
            ),
            move |_, app| {
                app.new(|_| DrawnHistory {
                    state,
                    first_id,
                    rendered: rows,
                })
                .into_any_element()
            },
        );
        let indices = rendered.borrow().clone();
        indices
    }
    fn rows(range: std::ops::Range<usize>) -> Vec<Message> {
        range
            .map(|index| {
                serde_json::from_value(serde_json::json!({
            "id":format!("message-{index:05}"),"role":"user","text":format!("Message {index}"),
            "revision":"ab".repeat(32),"textLength":14,"offset":0
        })).expect("ordinary stored history response")
            })
            .collect()
    }
    #[::core::prelude::v1::test]
    fn history_layout_scratch_preserves_identity_and_discards_prior_bytes() {
        use sha2::{Digest, Sha256};
        let mut messages = rows(1..3);
        messages[0].text = "Ω\n\"".repeat(2000);
        let mut scratch = Vec::new();
        messages[0].row_layout_identity_in(&mut scratch).unwrap();
        let allocated = scratch.capacity();
        let expected = serde_json::to_vec(&serde_json::json!([
            "message-00002", "ab".repeat(32), "user", 0, 14,
            false, null, null, null, null, null, false, null, false, "Message 2", null
        ])).unwrap();
        let identity = messages[1].row_layout_identity_in(&mut scratch).unwrap();
        assert_eq!(scratch.capacity(), allocated);
        assert_eq!(scratch, expected);
        assert_eq!(identity, <[u8; 32]>::from(Sha256::digest(&expected)));
        messages[1].text.push('!');
        assert_ne!(messages[1].row_layout_identity_in(&mut scratch), Some(identity));
    }
    #[gpui_kit::test]
    fn paged_layout_cache_tracks_both_edges_and_refreshes_replaced_rows(cx: &mut TestAppContext) {
        let _cx = cx.add_empty_window();
        let mut v = HistoryViewport::new();
        v.apply(&rows(20..80), None, true, true);
        for range in [20..100, 40..120, 30..110, 10..110, 10..70, 10..10] {
            let mut next = rows(range);
            if let Some(row) = next.iter_mut().find(|row| row.id == "message-00040") {
                row.set_helpful(true);
            }
            v.apply_page(&next, None, true, true, true);
            assert_eq!(v.layouts, next.iter().map(Message::row_layout_identity).collect::<Vec<_>>());
            assert!(v.positions.is_empty());
        }
        let mut replacement = rows(0..20);
        v.apply(&replacement, None, true, true);
        let before = v.layouts[7];
        replacement[7].text.push('!');
        v.apply(&replacement, None, true, true);
        assert_ne!(before, v.layouts[7]);
        assert_eq!(v.layouts[7], replacement[7].row_layout_identity());
    }

    #[gpui_kit::test]
    fn chat_switch_animates_once_and_obsolete_reads_cannot_land_on_return(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let a = Some(Selection { project_id: "p".into(), task_id: Some("a".into()) });
        let b = Some(Selection { project_id: "p".into(), task_id: Some("b".into()) });
        let mut v = HistoryViewport::new();
        v.select(&a);
        assert!(v.entrance(Instant::now(), true).is_none());
        let first = v.begin_read();
        let latest = v.begin_read();
        assert!(!v.current_read(first) && v.current_read(latest));
        v.apply(&rows(0..32), None, true, true);
        let start = v.entered_at.unwrap();
        assert_eq!(v.entrance(start, true), Some(1.));
        assert!(v.entrance(start + Duration::from_millis(60), true).unwrap() < 0.3);
        assert!(v.entrance(start + Duration::from_millis(140), true).is_none());
        v.apply(&rows(0..33), None, true, true);
        assert!(v.entered_at.is_none(), "refresh replayed the entrance");
        v.state.scroll_to(ListOffset { item_ix: 9, offset_in_item: px(5.) });
        draw(&v.state, 0, 420., cx);
        v.select(&b);
        assert!(!v.current_read(latest));
        v.apply(&rows(100..132), None, true, true);
        assert!(v.entrance(Instant::now(), false).is_none());
        assert!(v.entrance(Instant::now(), true).is_none());
        let parked = v.select(&a).expect("old chat position");
        assert!(!v.current_read(latest));
        v.apply(&rows(0..36), Some(parked), false, true);
        assert!(v.entered_at.is_none(), "restoring a position replayed the entrance");
        assert_eq!(v.state.logical_scroll_top().item_ix, 9);
    }

    #[gpui_kit::test]
    fn chat_stream_keeps_readers_anchored_through_page_growth_and_settlement(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut v = HistoryViewport::new();
        v.apply(&rows(0..80), None, true, true);
        draw(&v.state, 0, 400., cx);
        v.sync_live_rows(2, 21);
        draw(&v.state, 0, 400., cx);
        assert!(v.state.is_following_tail());
        v.state.scroll_to(ListOffset { item_ix: 41, offset_in_item: px(9.) });
        draw(&v.state, 0, 400., cx);
        let reading = v.current_anchor().unwrap();
        for (count, bytes) in [(2, 302), (3, 4612), (5, 12708), (2, 39)] {
            v.sync_live_rows(count, bytes);
            assert_eq!(v.state.item_count(), 80 + count);
            draw(&v.state, 0, 400., cx);
            assert!(v.current_anchor().as_ref() == Some(&reading));
        }
        v.apply(&rows(0..82), Some(reading.clone()), false, true);
        draw(&v.state, 0, 400., cx);
        assert_eq!(v.state.item_count(), 82);
        assert!(v.current_anchor().as_ref() == Some(&reading));
        v.set_reading_pause(false);
        draw(&v.state, 0, 400., cx);
        assert!(v.state.is_following_tail());
    }

    #[gpui_kit::test]
    fn transcript_refresh_preserves_question_through_growth_and_prepend(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        let mut view = HistoryViewport::new();
        view.apply(&rows(20..22), None, true, true);
        draw(&view.state, 20, 400., cx);
        view.set_reading_pause(true);
        draw(&view.state, 20, 400., cx);
        let question = view.current_anchor().expect("short conversation stays paused");
        assert_eq!(question.id, "message-00020");
        let started = std::time::Instant::now();
        let mut rendered = 0;
        let mut messages = rows(20..600);
        for turn in 0..20 {
            let first = 20 - turn;
            if turn > 0 {
                messages.insert(0, rows(first..first + 1).pop().unwrap());
            }
            messages.last_mut().unwrap().text.push_str(&"long answer ".repeat(40));
            let anchor = view.current_anchor().unwrap();
            view.apply(&messages, Some(anchor), false, true);
            view.state.remeasure_items(messages.len()-1..messages.len());
            let visible = draw(&view.state, first, 400., cx);
            rendered += visible.len();
            assert!(visible.contains(&turn) && visible.len() < 50);
            assert_eq!(view.current_anchor().unwrap().id, question.id);
        }
        eprintln!("20 transcript refreshes and test draws, {} rows, {} materialized row indices across frames, {:?}",
            messages.len(), rendered, started.elapsed());
        view.set_reading_pause(false);
        draw(&view.state, 1, 400., cx);
        assert!(view.state.is_following_tail());
    }

    #[gpui_kit::test]
    fn saved_history_navigation_parks_body_and_pixel_offsets_until_latest(
        cx: &mut TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let chat = |task: &str| Some(Selection {
            project_id: "project".into(),
            task_id: Some(task.into()),
        });
        let mut first = rows(0..40);
        first[15] = serde_json::from_value(serde_json::json!({
            "id":"message-00015","role":"assistant","text":"Second part",
            "revision":"ab".repeat(32),"textLength":24000,"offset":12000
        })).unwrap();
        let mut view = HistoryViewport::new();
        view.select(&chat("first"));
        view.apply(&first, None, true, true);
        view.state.scroll_to(ListOffset { item_ix: 15, offset_in_item: px(7.) });
        assert!(draw(&view.state, 0, 400., cx).contains(&15));
        assert!(view.select(&chat("second")).is_none());
        view.apply(&rows(0..40), None, true, true);
        let parked = view.select(&chat("first")).unwrap();
        assert_eq!(parked.id, "message-00015");
        assert_eq!(parked.position.as_ref().unwrap().body_offset, 12000);
        assert_eq!(parked.position.as_ref().unwrap().revision, "ab".repeat(32));
        view.apply(&first, Some(parked), false, true);
        assert!(draw(&view.state, 0, 400., cx).contains(&15));
        let restored = view.current_anchor().unwrap();
        assert_eq!(restored.offset, px(7.));
        assert_eq!(restored.position.unwrap().body_offset, 12000);
        // The last part is shorter than the viewport. Earlier rows fill
        // the space above it, but returning to the chat must keep part 2.
        first.truncate(16);
        let short = Bookmark {
            id: first[15].id.clone(), offset: px(0.), top_layout: first[15].row_layout_identity(), position: first[15].reading_position(),
        };
        view.apply(&first, Some(short), false, false);
        assert!(draw(&view.state, 0, 400., cx).contains(&15));
        assert!(view.state.logical_scroll_top().item_ix < 15);
        view.select(&chat("second"));
        let saved = view.select(&chat("first")).unwrap();
        assert_ne!(saved.id, "message-00015");
        assert_eq!(saved.position.unwrap().message_id, "message-00015");
        view.apply(&rows(20..40), None, true, true);
        draw(&view.state, 20, 400., cx);
        assert!(view.current_anchor().is_none());
    }
    #[gpui_kit::test]
    fn six_hundred_variable_rows_keep_the_live_scroll_anchor_and_materialize_only_the_viewport(
        cx: &mut TestAppContext,
    ) {
        use super::super::saved_history::retained_window;
        let mut retained = rows(9360..10000);
        assert_eq!(retained_window(&retained, false, None), 40..640);
        assert_eq!(retained_window(&retained, true, None), 0..600);
        for row in &mut retained {
            row.text = "β".repeat(8192);
        }
        let limited = retained_window(&retained, false, Some("message-09360"));
        assert_eq!(limited.start, 0);
        assert!(limited.len() < 130 && limited.len() > 1);
        let cx = cx.add_empty_window();
        let primary = Some(Selection {
            project_id: "project".into(),
            task_id: Some("first".into()),
        });
        let other = Some(Selection {
            project_id: "project".into(),
            task_id: Some("second".into()),
        });
        let mut view = HistoryViewport::new();
        view.select(&primary);
        view.apply(&rows(9420..10000), None, true, true);
        view.state.scroll_to(ListOffset {
            item_ix: 180,
            offset_in_item: px(9.),
        });
        let first = draw(&view.state, 9420, 400., cx);
        assert!(first.contains(&180) && first.len() < 50);
        let anchor = view.current_anchor().expect("reader is above the tail");
        assert_eq!(anchor.id, "message-09600");
        view.apply(&rows(9400..10000), Some(anchor.clone()), false, true);
        assert_eq!(view.state.item_count(), 600);
        let second = draw(&view.state, 9400, 320., cx);
        assert!(second.contains(&200) && second.len() < 50);
        assert_eq!(view.current_anchor().unwrap().id, anchor.id);
        assert_eq!(view.state.logical_scroll_top().offset_in_item, px(9.));
        view.apply(&rows(9380..9980), Some(anchor.clone()), false, false);
        assert!(draw(&view.state, 9380, 320., cx).contains(&220));
        assert_eq!(view.state.logical_scroll_top().offset_in_item, px(9.));
        view.select(&other);
        view.apply(&rows(0..20), None, true, true);
        let parked = view.select(&primary).expect("first chat bookmark");
        assert_eq!(parked.id, anchor.id);
        view.apply(&rows(9581..9621), Some(parked), false, false);
        assert!(draw(&view.state, 9581, 320., cx).contains(&19));
        assert_eq!(view.state.logical_scroll_top().offset_in_item, px(9.));
    }
}
