//! Pure ChatCache window tests, not native UI/source/performance evidence.
//! Calls require the actual inherent API; no absent-feature fallback remains.
use musebench_core::{model::*, protocol::*};
use std::sync::Arc;

const TASK: &str = "fixture-history";

fn key(index: usize) -> MessageKey {
    MessageKey {
        task_id: TASK.into(),
        message_id: format!("m{index:05}"),
    }
}
fn page(start: usize, end: usize) -> HistoryPage {
    HistoryPage {
        messages: (start..end)
            .map(|index| MessagePreview {
                id: key(index).message_id,
                role: if index % 2 == 0 { "assistant" } else { "user" }.into(),
                at: format!("2026-11-06T00:{:02}:00.000Z", index % 60),
                turn_id: None,
                text_preview: format!("Message {index}\ncafé 漢字\n{}", "line\n".repeat(index % 4)),
                preview_incomplete: true,
                capture_truncated: false,
                body_ref: format!("body-{index}"),
                attachments: vec![],
            })
            .collect(),
        next_cursor: (start > 0).then(|| format!("before-{start}")),
        coverage: "app-received".into(),
        total: 10_000,
    }
}
fn body(text: &str) -> TextChunk {
    TextChunk {
        text: text.into(),
        record_revision: "1".into(),
        next_cursor: None,
        capture_truncated: false,
        coverage: "app-received".into(),
    }
}
fn load(cache: &mut ChatCache, kind: PageKind, start: usize, end: usize) {
    let ticket = cache.begin_page(kind).unwrap();
    cache.apply_page(TASK, &ticket, page(start, end)).unwrap();
}
fn six_hundred() -> ChatCache {
    let mut cache = ChatCache::new("window-generation");
    cache.activate(TASK);
    load(&mut cache, PageKind::Latest, 9900, 10_000);
    for start in (9400..9900).step_by(100).rev() {
        load(&mut cache, PageKind::Prepend, start, start + 100);
    }
    assert_eq!(cache.active().unwrap().messages.len(), 600);
    cache
}
fn ids(cache: &ChatCache) -> Vec<String> {
    cache
        .active()
        .unwrap()
        .messages
        .iter()
        .map(|message| message.key.message_id.clone())
        .collect()
}

#[test]
fn six_real_prepends_keep_six_hundred_and_move_the_oldest_identity() {
    let mut cache = six_hundred();
    for cycle in 0..6 {
        let old_start = 9400 - cycle * 100;
        let retained = key(old_start + 3);
        let anchor = ScrollAnchor::Message {
            key: retained.clone(),
            offset_milli_px: 12_345,
        };
        cache.set_scroll(anchor.clone()).unwrap();
        let removed = cache.retain_oldest(TASK, 500).unwrap();
        assert_eq!(
            removed.len(),
            100,
            "each cycle must really remove newest100"
        );
        assert_eq!(cache.active().unwrap().messages.len(), 500);
        assert_eq!(
            removed,
            (old_start + 500..old_start + 600)
                .map(key)
                .collect::<Vec<_>>()
        );
        let ticket = cache.begin_page(PageKind::Prepend).unwrap();
        assert_eq!(
            ticket.cursor(),
            Some(format!("before-{old_start}").as_str())
        );
        cache
            .apply_page(TASK, &ticket, page(old_start - 100, old_start))
            .unwrap();
        let state = cache.active().unwrap();
        assert_eq!(state.messages.len(), 600);
        assert_eq!(state.total, 10_000);
        assert_eq!(state.messages.first().unwrap().key, key(old_start - 100));
        assert_eq!(state.messages.last().unwrap().key, key(old_start + 499));
        assert_eq!(state.scroll, anchor);
        assert_eq!(state.messages[103].key, retained);
    }
}

#[test]
fn trim_preserves_kept_models_bodies_selection_expansion_and_anchor() {
    let mut cache = six_hundred();
    let retained_key = key(9403);
    let ticket = cache.begin_body(&retained_key, None).unwrap();
    cache
        .apply_text(&ticket, body("café 漢字 retained"))
        .unwrap();
    cache.select(&retained_key, 0..4).unwrap();
    cache.set_expanded(&retained_key, true).unwrap();
    let anchor = ScrollAnchor::Message {
        key: retained_key.clone(),
        offset_milli_px: -800,
    };
    cache.set_scroll(anchor.clone()).unwrap();
    let retained_model = cache.active().unwrap().messages[3].clone();
    cache.retain_oldest(TASK, 500).unwrap();
    let state = cache.active().unwrap();
    assert_eq!(state.messages.len(), 500);
    assert!(Arc::ptr_eq(&retained_model, &state.messages[3]));
    assert_eq!(
        state.messages[3].body.as_ref().unwrap().text,
        "café 漢字 retained"
    );
    assert_eq!(state.coverage, "app-received");
    assert_eq!(state.total, 10_000);
    assert_eq!(state.next_cursor.as_deref(), Some("before-9400"));
    assert_eq!(state.scroll, anchor);
    assert_eq!(cache.selected_text().as_deref(), Some("café"));
    assert!(cache.is_expanded(&retained_key));
}

#[test]
fn removed_models_release_bodies_and_clear_selection_expansion_and_dangling_scroll() {
    let mut cache = six_hundred();
    let removed_key = key(9999);
    let ticket = cache.begin_body(&removed_key, None).unwrap();
    cache
        .apply_text(&ticket, body("removed hydrated body"))
        .unwrap();
    cache.select(&removed_key, 0..7).unwrap();
    cache.set_expanded(&removed_key, true).unwrap();
    cache
        .set_scroll(ScrollAnchor::Message {
            key: removed_key.clone(),
            offset_milli_px: 333,
        })
        .unwrap();
    let weak = Arc::downgrade(cache.active().unwrap().messages.last().unwrap());
    let removed = cache.retain_oldest(TASK, 500).unwrap();
    assert_eq!(removed.last(), Some(&removed_key));
    assert!(
        weak.upgrade().is_none(),
        "cache must release removed hydrated model"
    );
    assert_eq!(cache.selected_text(), None);
    assert!(!cache.is_expanded(&removed_key));
    assert_eq!(cache.active().unwrap().scroll, ScrollAnchor::Bottom);
    // A later ordinary source admission of the same identity must not revive UI state.
    load(&mut cache, PageKind::Latest, 9999, 10_000);
    assert_eq!(cache.selected_text(), None);
    assert!(!cache.is_expanded(&removed_key));
}

#[test]
fn pretrim_page_cannot_restore_state_after_window_mutation() {
    let mut cache = six_hundred();
    let old = cache.begin_page(PageKind::Prepend).unwrap();
    cache.retain_oldest(TASK, 500).unwrap();
    let before = ids(&cache);
    assert_eq!(
        cache.apply_page(TASK, &old, page(9300, 9400)),
        Err(ModelError::Stale)
    );
    assert_eq!(ids(&cache), before);
}

#[test]
fn pretrim_body_for_a_retained_row_is_stale_but_fresh_body_can_complete() {
    let mut cache = six_hundred();
    let retained = key(9402);
    let old = cache.begin_body(&retained, None).unwrap();
    cache.retain_oldest(TASK, 500).unwrap();
    assert_eq!(
        cache.apply_text(&old, body("late old body")),
        Err(ModelError::Stale)
    );
    assert!(cache.active().unwrap().messages[2].body.is_none());
    let fresh = cache.begin_body(&retained, None).unwrap();
    cache.apply_text(&fresh, body("fresh body")).unwrap();
    assert_eq!(cache.active().unwrap().messages[2].text(), "fresh body");
}

#[test]
fn noop_trim_preserves_page_and_body_tickets_and_does_not_create_a_global_window_cap() {
    let mut cache = six_hundred();
    let page_ticket = cache.begin_page(PageKind::Prepend).unwrap();
    let body_ticket = cache.begin_body(&key(9401), None).unwrap();
    assert!(cache.retain_oldest(TASK, 600).unwrap().is_empty());
    cache
        .apply_text(&body_ticket, body("retained pending body"))
        .unwrap();
    cache
        .apply_page(TASK, &page_ticket, page(9300, 9400))
        .unwrap();
    assert_eq!(cache.active().unwrap().messages.len(), 700);
}

#[test]
fn invalid_trim_requests_do_not_mutate_rows_or_invalidate_a_pending_body() {
    let mut cache = six_hundred();
    let before = ids(&cache);
    let body_ticket = cache.begin_body(&key(9401), None).unwrap();
    assert_eq!(
        cache.retain_oldest("foreign-task", 500),
        Err(ModelError::Stale)
    );
    assert_eq!(cache.retain_oldest(TASK, 0), Err(ModelError::Rejected));
    assert_eq!(cache.retain_oldest(TASK, 601), Err(ModelError::Rejected));
    assert_eq!(ids(&cache), before);
    cache
        .apply_text(&body_ticket, body("still valid after refusal"))
        .unwrap();
    assert_eq!(
        cache.active().unwrap().messages[1].text(),
        "still valid after refusal"
    );
}

#[test]
fn trim_without_an_active_chat_is_refused() {
    let mut cache = ChatCache::new("empty-generation");
    assert_eq!(cache.retain_oldest(TASK, 1), Err(ModelError::NoActiveChat));
}

#[test]
fn trimming_a_newest_gap_segment_restores_the_actual_retained_oldest_frontier() {
    let mut cache = ChatCache::new("gap-generation");
    cache.activate(TASK);
    load(&mut cache, PageKind::Latest, 100, 200);
    load(&mut cache, PageKind::Latest, 900, 1000);
    assert_eq!(
        cache.active().unwrap().next_cursor.as_deref(),
        Some("before-900")
    );
    let removed = cache.retain_oldest(TASK, 100).unwrap();
    assert_eq!(removed, (900..1000).map(key).collect::<Vec<_>>());
    let older = cache.begin_page(PageKind::Prepend).unwrap();
    assert_eq!(older.cursor(), Some("before-100"));
    cache.apply_page(TASK, &older, page(0, 100)).unwrap();
    assert_eq!(
        ids(&cache),
        (0..200).map(|i| key(i).message_id).collect::<Vec<_>>()
    );
    assert_eq!(cache.active().unwrap().next_cursor, None);
}

#[test]
fn ordinary_history_keeps_existing_two_thousand_limit_without_implicit_trim() {
    let mut cache = ChatCache::new("ordinary-generation");
    cache.activate(TASK);
    load(&mut cache, PageKind::Latest, 9900, 10_000);
    for start in (8000..9900).step_by(100).rev() {
        load(&mut cache, PageKind::Prepend, start, start + 100);
    }
    assert_eq!(cache.active().unwrap().messages.len(), 2000);
    let before = ids(&cache);
    let ticket = cache.begin_page(PageKind::Prepend).unwrap();
    assert_eq!(
        cache.apply_page(TASK, &ticket, page(7900, 8000)),
        Err(ModelError::Capacity)
    );
    assert_eq!(ids(&cache), before);
}

#[test]
fn ordinary_body_ticket_survives_an_unrelated_same_chat_page_request() {
    let mut cache = six_hundred();
    let body_ticket = cache.begin_body(&key(9401), None).unwrap();
    let page_ticket = cache.begin_page(PageKind::Latest).unwrap();
    cache
        .apply_page(TASK, &page_ticket, page(9900, 10_000))
        .unwrap();
    cache
        .apply_text(&body_ticket, body("ordinary parallel body"))
        .unwrap();
    assert_eq!(
        cache.active().unwrap().messages[1].text(),
        "ordinary parallel body"
    );
}

#[test]
fn ordinary_invalidation_still_rejects_old_page_and_body_after_noop_trim() {
    let mut cache = six_hundred();
    let page_ticket = cache.begin_page(PageKind::Prepend).unwrap();
    let body_ticket = cache.begin_body(&key(9401), None).unwrap();
    assert!(cache.retain_oldest(TASK, 600).unwrap().is_empty());
    assert!(cache.apply_invalidation(
        "window-generation",
        &Invalidation {
            revision: Revision(1),
            changed_task_ids: vec![],
            resync: true
        }
    ));
    assert_eq!(
        cache.apply_page(TASK, &page_ticket, page(9300, 9400)),
        Err(ModelError::Stale)
    );
    assert_eq!(
        cache.apply_text(&body_ticket, body("old invalidated body")),
        Err(ModelError::Stale)
    );
    assert_eq!(cache.active().unwrap().messages.len(), 600);
}

#[test]
fn ordinary_cache_retains_eight_chats_and_drops_the_least_recent_ninth() {
    let mut cache = ChatCache::new("ordinary-lru-generation");
    for index in 0..9 {
        let task = format!("task-{index}");
        cache.activate(&task);
        let ticket = cache.begin_page(PageKind::Latest).unwrap();
        cache
            .apply_page(&task, &ticket, page(index, index + 1))
            .unwrap();
    }
    cache.activate("task-1");
    assert_eq!(cache.active().unwrap().messages.len(), 1);
    cache.activate("task-0");
    assert!(cache.active().unwrap().messages.is_empty());
}
