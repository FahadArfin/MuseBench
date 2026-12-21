//! Guard background history refreshes against concurrent reading and preserve
//! GPUI's measured heights for unchanged retained rows.
use super::{Bookmark, History, Message};
use std::ops::Range;

pub(super) fn can_restore(page: &History, current: Option<&Bookmark>) -> bool {
    let Some(anchor) = current else { return page.after.is_none() };
    top_row_matches(page, anchor)
        && anchor.position.as_ref().is_none_or(|part| {
            page.messages.iter().any(|m| m.id == part.message_id
                && m.reading_position().as_ref() == Some(part))
        })
}

// A resumed body part must still name the same revision and part. A
// top-pixel row may differ when the list backfills above a short last part.
pub(super) fn top_row_matches(page: &History, bookmark: &Bookmark) -> bool {
    bookmark.top_layout.is_some_and(|identity| page.messages.iter().any(|m|
        m.id == bookmark.id && m.row_layout_identity() == Some(identity)))
}

pub(super) fn resumable(page: &History, bookmark: &Bookmark) -> bool {
    top_row_matches(page, bookmark) && match &bookmark.position {
        Some(part) => page.messages.iter().any(|m|m.id==part.message_id && m.reading_position().as_ref()==Some(part)),
        None => page.messages.iter().any(|m|m.id==bookmark.id),
    }
}

// Compare presentation as well as revision. A different body part, local
// expansion or attachment can resize an otherwise identical stored message.
fn same_layout(a: &Message, b: &Message) -> bool {
    a.id == b.id && a.revision == b.revision && a.role == b.role
        && a.offset == b.offset && a.text_length == b.text_length
        && a.capture_truncated == b.capture_truncated && a.omitted_size == b.omitted_size && a.matched == b.matched
        && a.helpful == b.helpful && a.at == b.at && a.turn_id == b.turn_id
        && a.auto_preview_ready == b.auto_preview_ready && a.source == b.source
        && a.screenshot.is_none() && b.screenshot.is_none()
        && a.unverified_attachments == b.unverified_attachments
        && a.preview_links == b.preview_links && a.attachments == b.attachments
        && a.text == b.text && a.display_text == b.display_text
}

pub(super) fn changed_ranges(
    previous: &[Message],
    next: &[Message],
    closed_reader: bool,
) -> Vec<Range<usize>> {
    if next.is_empty() || previous.is_empty() {
        return Vec::new();
    }
    if closed_reader {
        return vec![0..next.len()];
    }
    // Retained windows are contiguous. A shifted window can reuse the same
    // run as HistoryViewport::apply. A reorder falls back to remeasurement.
    let (start, old) = if next[0].id == previous[0].id {
        (0, 0)
    } else if let Some(i) = previous.iter().position(|row| row.id == next[0].id) {
        (0, i)
    } else if let Some(i) = next.iter().position(|row| row.id == previous[0].id) {
        (i, 0)
    } else {
        return vec![0..next.len()];
    };
    let mut dirty: Vec<Range<usize>> = Vec::new();
    for (n, (a, b)) in previous[old..].iter().zip(&next[start..]).enumerate() {
        if a.id != b.id {
            return vec![0..next.len()];
        }
        if !same_layout(a, b) {
            let i = start + n;
            // Only adjacent changed retained rows share a measurement range.
            // A separated unchanged row keeps its cached height.
            if let Some(last) = dirty.last_mut().filter(|range| range.end == i) {
                last.end = i + 1;
            } else {
                dirty.push(i..i + 1);
            }
        }
    }
    // New rows are already unmeasured after the list splice.
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    fn rows(first: usize, count: usize) -> Vec<Message> {
        (first..first + count).map(|i| serde_json::from_value(serde_json::json!({
            "id": i.to_string(), "revision": "ab".repeat(32), "role": "assistant",
            "text": "x".repeat(i % 41 * 90 + 1), "textLength": i % 41 * 90 + 1, "offset": 0
        })).unwrap()).collect()
    }

    #[::core::prelude::v1::test]
    fn transcript_refresh_keeps_the_new_reading_target_or_rejects_a_stale_page() {
        let mut page = History {
            messages: rows(100, 20), context_usage: None, before: Some("100".into()), after: None,
        };
        let mut anchor = Bookmark { id: "105".into(), offset: px(13.), top_layout: page.messages[5].row_layout_identity(), position: None };
        assert!(can_restore(&page, Some(&anchor)));
        assert!(can_restore(&page, None));
        page.after = Some("119".into());
        assert!(!can_restore(&page, None));
        anchor.id = "99".into();
        assert!(!can_restore(&page, Some(&anchor)));
        anchor.id = "105".into();
        page.messages[6].offset = 12000;
        page.messages[6].text_length = 24000;
        anchor.position = page.messages[6].reading_position();
        assert!(can_restore(&page, Some(&anchor)));
        page.messages[6].revision = "cd".repeat(32);
        assert!(!can_restore(&page, Some(&anchor)));
    }

    #[::core::prelude::v1::test]
    fn resumed_history_detects_missing_or_replaced_reading_part() {
        let mut page=History {messages:rows(10,3),context_usage:None,before:None,after:None};
        let mut bookmark=Bookmark {id:"11".into(),offset:px(7.),top_layout:page.messages[1].row_layout_identity(),position:None};
        assert!(resumable(&page,&bookmark));
        bookmark.id="missing".into();
        assert!(!resumable(&page,&bookmark));
        bookmark.id="11".into();
        page.messages[1].offset=12000; page.messages[1].text_length=24000;
        bookmark.position=page.messages[1].reading_position();
        bookmark.top_layout=page.messages[1].row_layout_identity();
        assert!(resumable(&page,&bookmark));
        page.messages[1].revision="cd".repeat(32);
        assert!(!resumable(&page,&bookmark));
    }

    #[::core::prelude::v1::test]
    fn resumed_top_pixel_rejects_changed_row_even_with_an_unchanged_later_part() {
        let mut page=History {messages:rows(10,3),context_usage:None,before:None,after:None};
        let mut bookmark=Bookmark {id:"10".into(),offset:px(7.),top_layout:page.messages[0].row_layout_identity(),position:None};
        assert!(resumable(&page,&bookmark));
        page.messages[0].revision="cd".repeat(32);
        assert!(!resumable(&page,&bookmark));
        bookmark.top_layout=page.messages[0].row_layout_identity();
        page.messages[1].offset=12000;page.messages[1].text_length=24000;
        bookmark.position=page.messages[1].reading_position();
        assert!(resumable(&page,&bookmark));
        page.messages[0].text.push_str(" changed layout");
        assert!(!resumable(&page,&bookmark));
        assert!(page.messages[1].reading_position()==bookmark.position);
        bookmark.top_layout=None;
        assert!(!resumable(&page,&bookmark));
    }

    #[::core::prelude::v1::test]
    fn transcript_refresh_invalidates_only_changed_retained_heights() {
        let old = rows(100, 600);
        let mut new = rows(100, 600);
        assert_eq!(changed_ranges(&old, &new, false), Vec::<Range<usize>>::new());
        new[599].text.push_str("\nsecond line");
        assert_eq!(changed_ranges(&old, &new, false), vec![599..600]);
        new[120].display_text = Some("expanded".into());
        assert_eq!(changed_ranges(&old, &new, false), vec![120..121, 599..600]);
        new[120].display_text = None;
        new[50].attachments.push(serde_json::from_value(serde_json::json!({
            "kind":"file", "name":"example.txt"
        })).unwrap());
        assert_eq!(changed_ranges(&old, &new, false), vec![50..51, 599..600]);
        new[51].revision = "cd".repeat(32);
        new[598].text.push_str("another line");
        assert_eq!(changed_ranges(&old, &new, false), vec![50..52, 598..600]);
        assert_eq!(changed_ranges(&old, &new, true), vec![0..600]);
        let mut shifted = rows(120, 600);
        assert_eq!(changed_ranges(&old, &shifted, false), Vec::<Range<usize>>::new());
        shifted[579].revision = "cd".repeat(32);
        assert_eq!(changed_ranges(&old, &shifted, false), vec![579..580]);
        shifted.swap(3, 4);
        assert_eq!(changed_ranges(&old, &shifted, false), vec![0..600]);
        assert_eq!(changed_ranges(&old, &rows(100, 601), false), Vec::<Range<usize>>::new());
        assert_eq!(changed_ranges(&old, &rows(800, 20), false), vec![0..20]);
        assert!(changed_ranges(&old, &[], false).is_empty());
        assert!(changed_ranges(&[], &new, false).is_empty());
    }
}
