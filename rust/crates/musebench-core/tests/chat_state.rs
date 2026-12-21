use musebench_core::{model::*, protocol::*};
use std::sync::Arc;

fn full_draft() -> musebench_core::code_protocol::CodeDraftSaveParams {
    serde_json::from_value(serde_json::json!({"owner":{"projectId":"project","taskId":"a"},"expectedDraftRevision":"18446744073709551614","text":"你好 🧭 e\u{301}","mode":"plan","files":[{"path":"note.txt","hash":"a".repeat(64)}],"images":[{"id":"b".repeat(64),"name":"pixel.png","mime":"image/png","bytes":68}],"annotations":[]})).unwrap()
}

#[test]
fn full_draft_unicode_ime_undo_retains_attachments_and_unknown_never_replays() {
    use musebench_core::code_protocol::CodeMethod;
    let mut state = PromptShelfState::new("g".into(), full_draft());
    state.set_composing(true);
    assert_eq!(state.enter(), EnterBehavior::CompleteComposition);
    state.edit_text("日本 🧭").unwrap();
    state.set_composing(false);
    state.undo().unwrap();
    assert_eq!(state.draft.text, "你好 🧭 e\u{301}");
    state.redo().unwrap();
    assert_eq!(state.draft.images.len(), 1);
    assert_eq!(state.draft.files.len(), 1);
    state.begin("save-1", CodeMethod::CodeDraftSave).unwrap();
    state.edit_text("new edit while receipt missing").unwrap();
    state.mark_unknown("save-1").unwrap();
    assert_eq!(
        state.begin("save-2", CodeMethod::CodeDraftSave),
        Err(ModelError::UnknownMutation)
    );
    assert_eq!(state.draft.text, "new edit while receipt missing");
    assert_eq!(state.draft.expected_draft_revision.0, 18446744073709551614);
    assert_eq!(state.draft.images.len(), 1);
}

#[test]
fn full_history_find_binds_query_generation_target_and_selection_even_when_query_repeats() {
    use musebench_core::code_protocol::*;
    let target = full_draft().owner;
    let mut state = HistoryFindState::new("g".into());
    state.select(Some(target.clone()), 1);
    state.set_query("你好");
    let old = state.begin(CodeHistoryFindParamsDirection::Next).unwrap();
    state.set_query("other");
    state.set_query("你好");
    let result:CodeHistoryFind=serde_json::from_value(serde_json::json!({"coverage":"app-received","wrapped":false,"hit":{"messageId":"outside-loaded-page","role":"assistant","offset":2,"length":2,"excerptOffset":0,"excerpt":"🧭你好","captureTruncated":true}})).unwrap();
    assert_eq!(state.apply(&old, result.clone()), Err(ModelError::Stale));
    let current = state.begin(CodeHistoryFindParamsDirection::Next).unwrap();
    state.apply(&current, result.clone()).unwrap();
    assert_eq!(
        state
            .result
            .as_ref()
            .unwrap()
            .hit
            .as_ref()
            .unwrap()
            .message_id,
        "outside-loaded-page"
    );
    state.select(Some(target), 2);
    assert_eq!(state.apply(&current, result), Err(ModelError::Stale));
}

#[test]
fn shelf_applied_receipt_for_previous_edit_retains_current_text_and_both_prompts() {
    use musebench_core::code_protocol::*;
    let mut state = PromptShelfState::new("g".into(), full_draft());
    state
        .begin("restore", CodeMethod::CodePromptsRestore)
        .unwrap();
    state.edit_text("typed during restore").unwrap();
    let receipt:MutationReceipt<CodeShelf>=serde_json::from_value(serde_json::json!({"operationId":"restore","method":"code.prompts.restore","target":{"projectId":"project","taskId":"a"},"outcome":"applied","stateRevision":"5","value":{"draftRevision":"18446744073709551615","draft":{"text":"restored","mode":"chat","files":[],"images":[]},"entries":[{"id":"parked-current","draft":{"text":"previous","mode":"plan","files":[],"images":[]}}]}})).unwrap();
    state.apply(receipt).unwrap();
    assert_eq!(state.draft.text, "typed during restore");
    assert_eq!(state.draft.images.len(), 1);
    assert_eq!(state.shelf.as_ref().unwrap().entries_inline().len(), 1);
    assert_eq!(state.draft.expected_draft_revision.0, u64::MAX);
    assert!(state.is_dirty());
}

#[test]
fn shelf_read_after_save_uses_draft_revision_and_never_replaces_newer_typing() {
    use musebench_core::code_protocol::*;
    let mut state = PromptShelfState::new("g".into(), full_draft());
    state.begin("save", CodeMethod::CodeDraftSave).unwrap();
    state
        .edit_text("IME committed 日本 after dispatch")
        .unwrap();
    let receipt:MutationReceipt<CodeDraftSaveEvidence>=serde_json::from_value(serde_json::json!({"operationId":"save","method":"code.draft.save","target":{"projectId":"project","taskId":"a"},"outcome":"applied","stateRevision":"7","value":{"owner":{"projectId":"project","taskId":"a"},"draft":{"text":"你好 🧭 e\u{301}","mode":"plan","files":[{"path":"note.txt","hash":"a".repeat(64)}],"images":[{"id":"b".repeat(64),"name":"pixel.png","mime":"image/png","bytes":68}]}}})).unwrap();
    state.saved(receipt).unwrap();
    assert_eq!(
        state.begin("too-early", CodeMethod::CodeDraftSave),
        Err(ModelError::SaveInFlight)
    );
    let shelf:CodeShelf=serde_json::from_value(serde_json::json!({"draftRevision":"18446744073709551615","draft":{"text":"你好 🧭 e\u{301}","mode":"plan","files":[{"path":"note.txt","hash":"a".repeat(64)}],"images":[{"id":"b".repeat(64),"name":"pixel.png","mime":"image/png","bytes":68}]},"entries":[]})).unwrap();
    state.load(shelf).unwrap();
    assert_eq!(state.draft.text, "IME committed 日本 after dispatch");
    assert_eq!(state.draft.expected_draft_revision.0, u64::MAX);
    state.begin("next", CodeMethod::CodeDraftSave).unwrap();
}

#[test]
fn attachment_edits_undo_as_complete_payload_and_reject_foreign_shelf_receipts() {
    use musebench_core::code_protocol::*;
    let mut state = PromptShelfState::new("g".into(), full_draft());
    let mut edited = state.draft.clone();
    edited.images.clear();
    edited.mode = CodeDraftSaveParamsMode::Chat;
    state.edit_payload(edited).unwrap();
    state.undo().unwrap();
    assert_eq!(state.draft.images.len(), 1);
    assert!(matches!(state.draft.mode, CodeDraftSaveParamsMode::Plan));
    state.begin("park", CodeMethod::CodePromptsPark).unwrap();
    let receipt:MutationReceipt<CodeShelf>=serde_json::from_value(serde_json::json!({"operationId":"park","method":"code.prompts.park","target":{"projectId":"foreign","taskId":"a"},"outcome":"applied","stateRevision":"1","value":{"draftRevision":"1","draft":null,"entries":[]}})).unwrap();
    assert_eq!(state.apply(receipt), Err(ModelError::Stale));
    assert!(state.is_pending());
    assert_eq!(state.draft.images.len(), 1);
}

#[test]
fn bounded_content_load_uses_utf16_offsets_and_rejects_cross_generation_or_hash() {
    use musebench_core::code_protocol::*;
    let value = serde_json::json!({"text":{"kind":"contentRef","bodyRef":"code-content:owned","encoding":"utf8","bytes":7,"characters":3,"hash":"a".repeat(64)}});
    let mut document = CodeContentDocument::new("g".into(), value).unwrap();
    let first = document.next_reference().unwrap();
    assert_eq!(first.body_ref, "code-content:owned");
    let chunk = CodeContentChunk {
        kind: CodeContentChunkKind::ContentChunk,
        body_ref: first.body_ref.clone(),
        encoding: ContentEncoding::Utf8,
        hash: first.hash.clone(),
        offset: 0,
        total_characters: 3,
        text: "🧭".into(),
        next_cursor: Some("second".into()),
    };
    assert_eq!(
        document.apply("other", chunk.clone()),
        Err(ModelError::Stale)
    );
    document.apply("g", chunk).unwrap();
    let mut last = CodeContentChunk {
        kind: CodeContentChunkKind::ContentChunk,
        body_ref: first.body_ref,
        encoding: ContentEncoding::Utf8,
        hash: first.hash,
        offset: 2,
        total_characters: 3,
        text: "界".into(),
        next_cursor: None,
    };
    last.hash = "b".repeat(64);
    assert_eq!(document.apply("g", last.clone()), Err(ModelError::Stale));
    last.hash = "a".repeat(64);
    document.apply("g", last).unwrap();
    assert!(document.next_reference().is_none());
    assert_eq!(document.value()["text"], "🧭界");
}

#[test]
fn content_assembly_budget_includes_document_and_incomplete_chunk_buffer() {
    use musebench_core::code_protocol::*;
    let value = serde_json::json!({"retained":"r".repeat(256*1024),"text":{"kind":"contentRef","bodyRef":"code-content:large","encoding":"utf8","bytes":8*1024*1024,"characters":8*1024*1024,"hash":"a".repeat(64)}});
    let mut document = CodeContentDocument::new("g".into(), value).unwrap();
    let reference = document.next_reference().unwrap();
    let chunk = CodeContentChunk {
        kind: CodeContentChunkKind::ContentChunk,
        body_ref: reference.body_ref,
        encoding: ContentEncoding::Utf8,
        hash: reference.hash,
        offset: 0,
        total_characters: 8 * 1024 * 1024,
        text: "x".repeat(8 * 1024 * 1024 - 128 * 1024),
        next_cursor: Some("more".into()),
    };
    assert_eq!(document.apply("g", chunk), Err(ModelError::Capacity));
}

#[test]
fn known_conflict_requires_fresh_authoritative_read_and_explicit_review() {
    use musebench_core::code_protocol::*;
    let mut state = PromptShelfState::new("g".into(), full_draft());
    state.edit_text("retained local 日本").unwrap();
    state.begin("save", CodeMethod::CodeDraftSave).unwrap();
    state.reject("save", true).unwrap();
    assert_eq!(state.review_conflict(), Err(ModelError::Conflict));
    let shelf:CodeShelf=serde_json::from_value(serde_json::json!({"draftRevision":"7","draft":{"text":"authoritative","mode":"chat","files":[],"images":[]},"entries":[]})).unwrap();
    state.load(shelf).unwrap();
    assert_eq!(state.draft.text, "retained local 日本");
    assert_eq!(
        state.begin("automatic-retry", CodeMethod::CodeDraftSave),
        Err(ModelError::Conflict)
    );
    state.review_conflict().unwrap();
    state
        .begin("explicit-reviewed-save", CodeMethod::CodeDraftSave)
        .unwrap();
    assert_eq!(state.draft.expected_draft_revision.0, 7);
    assert_eq!(state.draft.images.len(), 1);
}

fn message(id: &str, text: &str, body_ref: &str) -> MessagePreview {
    MessagePreview {
        id: id.into(),
        role: "assistant".into(),
        at: "2026-11-05".into(),
        turn_id: None,
        text_preview: text.into(),
        preview_incomplete: false,
        capture_truncated: false,
        body_ref: body_ref.into(),
        attachments: vec![],
    }
}
fn page(messages: Vec<MessagePreview>) -> HistoryPage {
    HistoryPage {
        messages,
        next_cursor: Some("older".into()),
        coverage: "app-received".into(),
        total: 10000,
    }
}
fn draft(text: &str, token: &str) -> DraftSummary {
    DraftSummary {
        project_id: "project".into(),
        task_id: Some("a".into()),
        text: text.into(),
        mode: "code".into(),
        draft_revision: token.into(),
        has_attachments: false,
    }
}

#[test]
fn clean_snapshots_follow_empty_prompt_empty_before_first_unicode_save() {
    let mut model = ComposerModel::new("g", draft("", "A"));
    assert_eq!(
        model.reconcile_clean_snapshot("g", draft("transient prompt", "B"), ""),
        CleanSnapshotReconciliation::TextChanged
    );
    assert_eq!(
        model.reconcile_clean_snapshot("g", draft("", "C"), "transient prompt"),
        CleanSnapshotReconciliation::TextChanged
    );
    model
        .edit("First edit 你好 🧭 e\u{301}\nsecond line")
        .unwrap();
    assert_eq!(
        model
            .begin_save()
            .unwrap()
            .request()
            .expected_draft_revision,
        "C"
    );
}

#[test]
fn clean_same_text_refreshes_metadata_but_foreign_or_queued_input_does_not() {
    let mut model = ComposerModel::new("g", draft("original", "A"));
    assert_eq!(
        model.reconcile_clean_snapshot("g", draft("original", "B"), "original"),
        CleanSnapshotReconciliation::MetadataChanged
    );
    assert_eq!(
        model.reconcile_clean_snapshot("g", draft("original", "B"), "original"),
        CleanSnapshotReconciliation::Unchanged
    );
    for (generation, summary, buffer) in [
        ("other", draft("replacement", "C"), "original"),
        (
            "g",
            DraftSummary {
                task_id: Some("other".into()),
                ..draft("replacement", "C")
            },
            "original",
        ),
        (
            "g",
            DraftSummary {
                project_id: "other".into(),
                ..draft("replacement", "C")
            },
            "original",
        ),
        ("g", draft("replacement", "C"), "queued native edit"),
    ] {
        assert_eq!(
            model.reconcile_clean_snapshot(generation, summary, buffer),
            CleanSnapshotReconciliation::Deferred
        );
        assert_eq!(model.text(), "original");
        assert_eq!(model.owner().draft_revision, "B");
    }
}

#[test]
fn dirty_pending_conflict_and_unknown_snapshots_never_rebase_or_replay() {
    for state in [
        DraftSaveState::Dirty,
        DraftSaveState::Saving,
        DraftSaveState::Conflict,
        DraftSaveState::Unknown,
    ] {
        let mut model = ComposerModel::new("g", draft("original", "A"));
        model.edit("local edit").unwrap();
        let ticket = if state == DraftSaveState::Dirty {
            None
        } else {
            Some(model.begin_save().unwrap())
        };
        if state == DraftSaveState::Conflict {
            model.reject_save(ticket.as_ref().unwrap(), true).unwrap();
        }
        if state == DraftSaveState::Unknown {
            model.mark_unknown(ticket.as_ref().unwrap()).unwrap();
        }
        assert_eq!(
            model.reconcile_clean_snapshot("g", draft("independent change", "C"), "local edit"),
            CleanSnapshotReconciliation::Deferred
        );
        assert_eq!(model.text(), "local edit");
        assert_eq!(model.owner().draft_revision, "A");
        assert_eq!(model.save_state(), &state);
        assert_eq!(
            model.pending_expected_revision(),
            if matches!(state, DraftSaveState::Saving | DraftSaveState::Unknown) {
                Some("A")
            } else {
                None
            }
        );
        match state {
            DraftSaveState::Unknown => assert!(matches!(
                model.begin_save(),
                Err(ModelError::UnknownMutation)
            )),
            DraftSaveState::Conflict => {
                assert!(matches!(model.begin_save(), Err(ModelError::Conflict)))
            }
            DraftSaveState::Saving => {
                assert!(matches!(model.begin_save(), Err(ModelError::SaveInFlight)));
                let ticket = ticket.unwrap();
                assert_eq!(ticket.request().text, "local edit");
                assert_eq!(ticket.request().expected_draft_revision, "A");
                model
                    .complete_save(
                        &ticket,
                        DraftReceipt {
                            project_id: "project".into(),
                            task_id: Some("a".into()),
                            durable: true,
                            draft_revision: "D".into(),
                        },
                    )
                    .unwrap();
            }
            _ => assert_eq!(
                model
                    .begin_save()
                    .unwrap()
                    .request()
                    .expected_draft_revision,
                "A"
            ),
        }
    }
}

#[test]
fn clean_external_text_defers_when_local_undo_history_or_ime_would_be_lost() {
    let mut model = ComposerModel::new("g", draft("original", "A"));
    model.edit("local").unwrap();
    model.undo().unwrap();
    assert_eq!(model.save_state(), &DraftSaveState::Saved);
    assert_eq!(
        model.reconcile_clean_snapshot("g", draft("external", "B"), "original"),
        CleanSnapshotReconciliation::Deferred
    );
    model.redo().unwrap();
    assert_eq!(model.text(), "local");
    let mut pristine = ComposerModel::new("g", draft("original", "A"));
    pristine.set_composing(true);
    assert_eq!(
        pristine.reconcile_clean_snapshot("g", draft("external", "B"), "original"),
        CleanSnapshotReconciliation::Deferred
    );
}

// Test-owned bridge: the Node actual-controller regression supplies snapshots
// through environment variables, then uses the real Rust save ticket at CAS.
#[test]
fn actual_controller_clean_snapshot_bridge() {
    let Ok(initial) = std::env::var("MUSE_TEST_INITIAL_REVISION") else {
        return;
    };
    let read = |key| std::env::var(key).unwrap();
    let summary = |text: String, revision: String| DraftSummary {
        project_id: read("MUSE_TEST_PROJECT"),
        task_id: Some(read("MUSE_TEST_TASK")),
        text,
        draft_revision: revision,
        mode: "muse".into(),
        has_attachments: false,
    };
    let mut model = ComposerModel::new("test-generation", summary(String::new(), initial));
    model.reconcile_clean_snapshot(
        "test-generation",
        summary(
            read("MUSE_TEST_TRANSIENT_TEXT"),
            read("MUSE_TEST_TRANSIENT_REVISION"),
        ),
        "",
    );
    let buffer = model.text().to_owned();
    model.reconcile_clean_snapshot(
        "test-generation",
        summary(String::new(), read("MUSE_TEST_FINAL_REVISION")),
        &buffer,
    );
    let text = read("MUSE_TEST_EDIT");
    model.edit(&text).unwrap();
    let ticket = model.begin_save().unwrap();
    assert_eq!(ticket.request().text, text);
    println!(
        "RUST_RECONCILED_REVISION:{}",
        ticket.request().expected_draft_revision
    );
}
fn load(cache: &mut ChatCache, task: &str, messages: Vec<MessagePreview>) {
    cache.activate(task);
    let ticket = cache.begin_page(PageKind::Latest).unwrap();
    cache.apply_page(task, &ticket, page(messages)).unwrap();
}

#[test]
fn identical_message_ids_keep_selection_expansion_and_scroll_chat_scoped() {
    let mut cache = ChatCache::new("g1");
    load(
        &mut cache,
        "a",
        vec![message("same", "A😀e\u{301}", "a-ref")],
    );
    let a = cache.active().unwrap().messages[0].key.clone();
    cache.select(&a, 1..4).unwrap();
    cache.set_expanded(&a, true).unwrap();
    cache
        .set_scroll(ScrollAnchor::Message {
            key: a.clone(),
            offset_milli_px: 1250,
        })
        .unwrap();
    load(&mut cache, "b", vec![message("same", "B", "b-ref")]);
    let b = cache.active().unwrap().messages[0].key.clone();
    assert_ne!(a.element_id(), b.element_id());
    assert_eq!(cache.selected_text(), None);
    assert!(!cache.is_expanded(&b));
    assert_eq!(cache.select(&a, 0..1), Err(ModelError::Stale));
    cache.activate("a");
    assert_eq!(cache.selected_text().as_deref(), Some("😀e\u{301}"));
    assert!(cache.is_expanded(&a));
    assert_eq!(
        cache.active().unwrap().scroll,
        ScrollAnchor::Message {
            key: a,
            offset_milli_px: 1250
        }
    );
}

#[test]
fn stale_page_after_switch_back_generation_reset_or_invalidation_is_rejected() {
    let mut cache = ChatCache::new("g1");
    cache.activate("a");
    let ticket = cache.begin_page(PageKind::Latest).unwrap();
    cache.activate("b");
    cache.activate("a");
    assert_eq!(
        cache.apply_page("a", &ticket, page(vec![message("old", "old", "r")])),
        Err(ModelError::Stale)
    );
    let ticket = cache.begin_page(PageKind::Latest).unwrap();
    assert!(cache.apply_invalidation(
        "g1",
        &Invalidation {
            revision: Revision(7),
            changed_task_ids: vec!["a".into()],
            resync: false
        }
    ));
    assert_eq!(
        cache.apply_page("a", &ticket, page(vec![])),
        Err(ModelError::Stale)
    );
    assert!(!cache.apply_invalidation(
        "g1",
        &Invalidation {
            revision: Revision(6),
            changed_task_ids: vec![],
            resync: true
        }
    ));
    assert!(!cache.apply_invalidation(
        "old-generation",
        &Invalidation {
            revision: Revision(99),
            changed_task_ids: vec![],
            resync: true
        }
    ));
    let ticket = cache.begin_page(PageKind::Latest).unwrap();
    cache.reset_generation("g2");
    cache.activate("a");
    assert_eq!(
        cache.apply_page("a", &ticket, page(vec![])),
        Err(ModelError::Stale)
    );
    assert!(cache.active().unwrap().messages.is_empty());
}

#[test]
fn prepend_and_stream_update_preserve_older_models_and_reader_anchor() {
    let mut cache = ChatCache::new("g1");
    load(
        &mut cache,
        "a",
        (1..=600)
            .map(|n| message(&n.to_string(), "old", &format!("r{n}")))
            .collect(),
    );
    let stable = cache.active().unwrap().messages[100].clone();
    let anchor = ScrollAnchor::Message {
        key: stable.key.clone(),
        offset_milli_px: 4321,
    };
    cache.set_scroll(anchor.clone()).unwrap();
    let ticket = cache.begin_page(PageKind::Prepend).unwrap();
    cache
        .apply_page("a", &ticket, page(vec![message("0", "older", "r0")]))
        .unwrap();
    assert_eq!(cache.active().unwrap().messages.len(), 601);
    let ticket = cache.begin_page(PageKind::Latest).unwrap();
    cache
        .apply_page(
            "a",
            &ticket,
            page(vec![message("600", "streamed new", "r600-new")]),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&stable, &cache.active().unwrap().messages[101]));
    assert_eq!(cache.active().unwrap().scroll, anchor);
    assert_eq!(cache.search_loaded("streamed").len(), 1);
    assert_eq!(
        cache
            .active()
            .unwrap()
            .messages
            .last()
            .unwrap()
            .preview
            .text_preview,
        "streamed new"
    );
    cache.set_scroll(ScrollAnchor::Bottom).unwrap();
    let ticket = cache.begin_page(PageKind::Latest).unwrap();
    cache
        .apply_page("a", &ticket, page(vec![message("601", "next", "r601")]))
        .unwrap();
    assert_eq!(cache.active().unwrap().scroll, ScrollAnchor::Bottom);
}

#[test]
fn changed_body_rejects_old_chunks_and_codepoint_selection_keeps_unicode() {
    let mut cache = ChatCache::new("g1");
    load(&mut cache, "a", vec![message("m", "preview", "r1")]);
    let key = cache.active().unwrap().messages[0].key.clone();
    let old = cache.begin_body(&key, None).unwrap();
    let page_ticket = cache.begin_page(PageKind::Latest).unwrap();
    cache
        .apply_page("a", &page_ticket, page(vec![message("m", "new", "r2")]))
        .unwrap();
    let chunk = || TextChunk {
        text: "Arabic العربية 中文 😀e\u{301}\n```rust\nlet x = 1;\n```".into(),
        record_revision: "hash2".into(),
        next_cursor: None,
        capture_truncated: false,
        coverage: "app-received".into(),
    };
    assert_eq!(cache.apply_text(&old, chunk()), Err(ModelError::Stale));
    let fresh = cache.begin_body(&key, None).unwrap();
    cache.apply_text(&fresh, chunk()).unwrap();
    cache.select(&key, 18..21).unwrap();
    assert_eq!(cache.selected_text().as_deref(), Some("😀e\u{301}"));
    assert_eq!(cache.search_loaded("let x").len(), 1);
    assert_eq!(
        cache.select(&key, 0..9999),
        Err(ModelError::InvalidSelection)
    );
}

#[test]
fn out_of_order_text_chunks_do_not_duplicate_or_mix_revisions() {
    let mut cache = ChatCache::new("g");
    load(&mut cache, "a", vec![message("m", "a", "r")]);
    let key = cache.active().unwrap().messages[0].key.clone();
    let first = cache.begin_body(&key, None).unwrap();
    cache
        .apply_text(
            &first,
            TextChunk {
                text: "😀".into(),
                record_revision: "hash".into(),
                next_cursor: Some("next".into()),
                capture_truncated: false,
                coverage: "app-received".into(),
            },
        )
        .unwrap();
    assert_eq!(
        cache.apply_text(
            &first,
            TextChunk {
                text: "duplicate".into(),
                record_revision: "hash".into(),
                next_cursor: None,
                capture_truncated: false,
                coverage: "app-received".into()
            }
        ),
        Err(ModelError::Stale)
    );
    let next = cache.begin_body(&key, Some("next".into())).unwrap();
    assert_eq!(
        cache.apply_text(
            &next,
            TextChunk {
                text: "mixed".into(),
                record_revision: "wrong".into(),
                next_cursor: None,
                capture_truncated: false,
                coverage: "app-received".into()
            }
        ),
        Err(ModelError::Stale)
    );
    cache
        .apply_text(
            &next,
            TextChunk {
                text: "e\u{301}".into(),
                record_revision: "hash".into(),
                next_cursor: None,
                capture_truncated: false,
                coverage: "app-received".into(),
            },
        )
        .unwrap();
    cache.select(&key, 0..3).unwrap();
    assert_eq!(cache.selected_text().as_deref(), Some("😀e\u{301}"));
}

#[test]
fn draft_receipt_is_bound_to_generation_owner_and_exact_saved_edit() {
    let mut composer = ComposerModel::new("g1", draft("", "d1"));
    composer.edit("first").unwrap();
    let ticket = composer.begin_save().unwrap();
    assert_eq!(ticket.request().expected_draft_revision, "d1");
    composer.edit("newer 😀\n中文").unwrap();
    let receipt = || DraftReceipt {
        project_id: "project".into(),
        task_id: Some("a".into()),
        durable: true,
        draft_revision: "d2".into(),
    };
    let mut wrong = receipt();
    wrong.task_id = Some("b".into());
    assert_eq!(
        composer.complete_save(&ticket, wrong),
        Err(ModelError::Stale)
    );
    composer.complete_save(&ticket, receipt()).unwrap();
    assert_eq!(composer.text(), "newer 😀\n中文");
    assert_eq!(composer.save_state(), &DraftSaveState::Dirty);
    let next = composer.begin_save().unwrap();
    assert_eq!(next.request().expected_draft_revision, "d2");
    assert_eq!(
        composer.complete_save(&ticket, receipt()),
        Err(ModelError::Stale)
    );
}

#[test]
fn unknown_committed_save_recovers_without_automatic_replay_and_keeps_newer_edit() {
    let mut composer = ComposerModel::new("g1", draft("", "d1"));
    composer.edit("committed, receipt lost").unwrap();
    let ticket = composer.begin_save().unwrap();
    composer.mark_unknown(&ticket).unwrap();
    assert_eq!(
        composer.begin_save().err(),
        Some(ModelError::UnknownMutation)
    );
    composer.edit("new local text").unwrap();
    composer
        .recover("g2", draft("committed, receipt lost", "d2"))
        .unwrap();
    assert_eq!(composer.text(), "new local text");
    assert_eq!(composer.save_state(), &DraftSaveState::Dirty);
    let new_ticket = composer.begin_save().unwrap();
    assert_eq!(new_ticket.request().expected_draft_revision, "d2");
    let receipt = DraftReceipt {
        project_id: "project".into(),
        task_id: Some("a".into()),
        durable: true,
        draft_revision: "d3".into(),
    };
    assert_eq!(
        composer.complete_save(&ticket, receipt.clone()),
        Err(ModelError::Stale)
    );
    composer.complete_save(&new_ticket, receipt).unwrap();
    assert_eq!(composer.save_state(), &DraftSaveState::Saved);
    let recovered = ComposerModel::new("g3", draft("new local text", "fresh-owner-token"));
    assert_eq!(recovered.text(), "new local text");
    assert_eq!(recovered.save_state(), &DraftSaveState::Saved);
}

#[test]
fn ime_enter_never_sends_and_multiline_unicode_undo_redo_survives() {
    let mut composer = ComposerModel::new("g", draft("start", "token"));
    composer.set_composing(true);
    assert_eq!(composer.enter(), EnterBehavior::CompleteComposition);
    assert_eq!(composer.text(), "start");
    composer.set_composing(false);
    assert_eq!(composer.enter(), EnterBehavior::InsertNewline);
    composer.edit("start\nالعربية 中文 😀e\u{301}").unwrap();
    composer.undo().unwrap();
    assert_eq!(composer.text(), "start");
    composer.redo().unwrap();
    assert_eq!(composer.text(), "start\nالعربية 中文 😀e\u{301}");
    assert_eq!(
        composer.edit(&"😀".repeat(8001)),
        Err(ModelError::DraftTooLong)
    );
    assert_eq!(composer.text(), "start\nالعربية 中文 😀e\u{301}");
}

#[test]
fn bounded_history_and_text_reject_overflow_without_discarding_reader_state() {
    let mut cache = ChatCache::new("g");
    load(&mut cache, "a", vec![message("m", "keep", "r")]);
    let key = cache.active().unwrap().messages[0].key.clone();
    let ticket = cache.begin_page(PageKind::Prepend).unwrap();
    assert_eq!(
        cache.apply_page(
            "a",
            &ticket,
            page(
                (0..2001)
                    .map(|n| message(&format!("x{n}"), "x", "x"))
                    .collect()
            )
        ),
        Err(ModelError::Capacity)
    );
    assert_eq!(cache.active().unwrap().messages.len(), 1);
    let body = cache.begin_body(&key, None).unwrap();
    assert_eq!(
        cache.apply_text(
            &body,
            TextChunk {
                text: "x".repeat(1024 * 1024 + 1),
                record_revision: "r".into(),
                next_cursor: None,
                capture_truncated: false,
                coverage: "app-received".into()
            }
        ),
        Err(ModelError::Capacity)
    );
    assert_eq!(cache.active().unwrap().messages[0].text(), "keep");
}

#[test]
fn newer_same_chat_page_wins_over_older_concurrent_request() {
    let mut cache = ChatCache::new("g");
    cache.activate("a");
    let older = cache.begin_page(PageKind::Latest).unwrap();
    let newer = cache.begin_page(PageKind::Latest).unwrap();
    cache
        .apply_page("a", &newer, page(vec![message("m", "new", "new-ref")]))
        .unwrap();
    assert_eq!(
        cache.apply_page("a", &older, page(vec![message("m", "old", "old-ref")])),
        Err(ModelError::Stale)
    );
    assert_eq!(cache.active().unwrap().messages[0].text(), "new");
}

#[test]
fn conflict_requires_authoritative_refresh_and_other_composer_ticket_is_rejected() {
    let mut a = ComposerModel::new("g", draft("", "d1"));
    let mut b = ComposerModel::new("g", draft("", "d1"));
    a.edit("same").unwrap();
    b.edit("same").unwrap();
    let a_ticket = a.begin_save().unwrap();
    let b_ticket = b.begin_save().unwrap();
    let receipt = DraftReceipt {
        project_id: "project".into(),
        task_id: Some("a".into()),
        durable: true,
        draft_revision: "d2".into(),
    };
    assert_eq!(b.complete_save(&a_ticket, receipt), Err(ModelError::Stale));
    b.reject_save(&b_ticket, true).unwrap();
    assert_eq!(b.begin_save().err(), Some(ModelError::Conflict));
    b.recover("g", draft("other owner text", "d3")).unwrap();
    assert_eq!(b.text(), "same");
    assert_eq!(
        b.begin_save().unwrap().request().expected_draft_revision,
        "d3"
    );
}

#[test]
fn same_revision_resync_invalidates_inflight_page_without_accepting_old_state() {
    let mut cache = ChatCache::new("g");
    cache.activate("a");
    assert!(cache.apply_invalidation(
        "g",
        &Invalidation {
            revision: Revision(7),
            changed_task_ids: vec!["a".into()],
            resync: false
        }
    ));
    let before_resync = cache.begin_page(PageKind::Latest).unwrap();
    assert!(cache.apply_invalidation(
        "g",
        &Invalidation {
            revision: Revision(7),
            changed_task_ids: vec![],
            resync: true
        }
    ));
    assert_eq!(
        cache.apply_page(
            "a",
            &before_resync,
            page(vec![message("m", "outdated read", "r")])
        ),
        Err(ModelError::Stale)
    );
    assert!(!cache.apply_invalidation(
        "g",
        &Invalidation {
            revision: Revision(6),
            changed_task_ids: vec![],
            resync: true
        }
    ));
    let fresh = cache.begin_page(PageKind::Latest).unwrap();
    cache
        .apply_page("a", &fresh, page(vec![message("m", "fresh", "r2")]))
        .unwrap();
}

#[test]
fn recovery_preserves_intentional_return_to_last_durable_text_after_unknown_save() {
    let mut composer = ComposerModel::new("g1", draft("A", "d1"));
    composer.edit("B").unwrap();
    let ticket = composer.begin_save().unwrap();
    composer.mark_unknown(&ticket).unwrap();
    composer.edit("A").unwrap();
    composer.recover("g2", draft("B", "d2")).unwrap();
    assert_eq!(composer.text(), "A");
    assert_eq!(composer.save_state(), &DraftSaveState::Dirty);
    assert_eq!(composer.begin_save().unwrap().request().text, "A");
}

#[test]
fn edits_and_undo_cannot_release_conflict_without_authoritative_recovery() {
    let mut composer = ComposerModel::new("g", draft("A", "d1"));
    composer.edit("B").unwrap();
    let ticket = composer.begin_save().unwrap();
    composer.reject_save(&ticket, true).unwrap();
    composer.edit("C").unwrap();
    assert_eq!(composer.begin_save().err(), Some(ModelError::Conflict));
    composer.undo().unwrap();
    assert_eq!(composer.begin_save().err(), Some(ModelError::Conflict));
    composer.recover("g", draft("external", "d2")).unwrap();
    assert_eq!(
        composer
            .begin_save()
            .unwrap()
            .request()
            .expected_draft_revision,
        "d2"
    );
}

#[test]
fn disjoint_latest_page_keeps_gap_cursor_and_backfill_inserts_in_chronological_place() {
    let mut cache = ChatCache::new("g");
    load(
        &mut cache,
        "a",
        vec![message("1", "one", "r1"), message("2", "two", "r2")],
    );
    let anchor = ScrollAnchor::Message {
        key: cache.active().unwrap().messages[0].key.clone(),
        offset_milli_px: 900,
    };
    cache.set_scroll(anchor.clone()).unwrap();
    let latest = cache.begin_page(PageKind::Latest).unwrap();
    cache
        .apply_page(
            "a",
            &latest,
            HistoryPage {
                messages: vec![message("5", "five", "r5"), message("6", "six", "r6")],
                next_cursor: Some("before5".into()),
                coverage: "app-received".into(),
                total: 6,
            },
        )
        .unwrap();
    assert_eq!(
        cache.active().unwrap().next_cursor.as_deref(),
        Some("before5")
    );
    let gap = cache.begin_page(PageKind::Prepend).unwrap();
    cache
        .apply_page(
            "a",
            &gap,
            HistoryPage {
                messages: vec![message("3", "three", "r3"), message("4", "four", "r4")],
                next_cursor: Some("before3".into()),
                coverage: "app-received".into(),
                total: 6,
            },
        )
        .unwrap();
    assert_eq!(
        cache.active().unwrap().next_cursor.as_deref(),
        Some("before3")
    );
    let gap = cache.begin_page(PageKind::Prepend).unwrap();
    cache
        .apply_page(
            "a",
            &gap,
            HistoryPage {
                messages: vec![message("1", "one", "r1"), message("2", "two", "r2")],
                next_cursor: None,
                coverage: "app-received".into(),
                total: 6,
            },
        )
        .unwrap();
    assert_eq!(
        cache
            .active()
            .unwrap()
            .messages
            .iter()
            .map(|m| m.key.message_id.as_str())
            .collect::<Vec<_>>(),
        vec!["1", "2", "3", "4", "5", "6"]
    );
    assert_eq!(cache.active().unwrap().next_cursor, None);
    assert_eq!(cache.active().unwrap().scroll, anchor);
}

#[test]
fn wider_gap_page_replaces_obsolete_older_frontier_without_stranding_earliest_history() {
    let mut cache = ChatCache::new("g");
    cache.activate("a");
    let numbered = |from: u32, to: u32, cursor: Option<&str>| HistoryPage {
        messages: (from..=to)
            .map(|n| message(&n.to_string(), &format!("body {n}"), &format!("r{n}")))
            .collect(),
        next_cursor: cursor.map(str::to_owned),
        coverage: "app-received".into(),
        total: 10,
    };
    let initial = cache.begin_page(PageKind::Latest).unwrap();
    cache
        .apply_page("a", &initial, numbered(5, 6, Some("before5")))
        .unwrap();
    let latest = cache.begin_page(PageKind::Latest).unwrap();
    cache
        .apply_page("a", &latest, numbered(9, 10, Some("before9")))
        .unwrap();
    let gap = cache.begin_page(PageKind::Prepend).unwrap();
    assert_eq!(gap.cursor(), Some("before9"));
    cache
        .apply_page("a", &gap, numbered(3, 8, Some("before3")))
        .unwrap();
    let oldest = cache.begin_page(PageKind::Prepend).unwrap();
    assert_eq!(oldest.cursor(), Some("before3"));
    cache
        .apply_page("a", &oldest, numbered(1, 2, None))
        .unwrap();
    assert_eq!(
        cache
            .active()
            .unwrap()
            .messages
            .iter()
            .map(|m| m.key.message_id.as_str())
            .collect::<Vec<_>>(),
        vec!["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"]
    );
    assert_eq!(cache.active().unwrap().next_cursor, None);
}
