use musebench_core::{code_protocol::*, code_state::*, protocol::Revision};
fn target(id: &str) -> Target {
    Target {
        project_id: "project-a".into(),
        task_id: Some(id.into()),
    }
}
fn ticket(id: &str, epoch: u64, method: CodeMethod) -> CodeTicket {
    CodeTicket {
        id: id.into(),
        generation: "g1".into(),
        selection_epoch: epoch,
        target: Some(target("task-a")),
        method,
        tasks_query: None,
    }
}
fn state() -> CodeViewState {
    CodeViewState::new("g1".into())
}
#[test]
fn refused_close_resumes_dirty_editing_only_after_settlement() {
    let mut s = state();
    s.select(Some(target("task-a")));
    s.set_draft("retained unsaved content".into()).unwrap();
    let t = ticket("read-close", s.selection_epoch, CodeMethod::CodeSnapshot);
    s.begin(t.clone()).unwrap();
    s.begin_close();
    assert!(!s.resume_close());
    s.apply(CodeEvent::Completed {
        ticket: t,
        result: Err(CodeFailure::Rejected),
    })
    .unwrap();
    assert!(s.resume_close());
    assert_eq!(s.draft(), "retained unsaved content");
    assert!(s.has_dirty_drafts());
    s.set_draft("still editable".into()).unwrap();
    assert!(!s.resume_close());
    let t = ticket(
        "unknown-close",
        s.selection_epoch,
        CodeMethod::CodeTaskRename,
    );
    s.begin(t.clone()).unwrap();
    s.begin_close();
    s.apply(CodeEvent::Completed {
        ticket: t,
        result: Err(CodeFailure::Unknown),
    })
    .unwrap();
    assert!(!s.resume_close());
    assert!(s.is_closing());
    assert!(s.has_unknown());
    assert_eq!(s.draft(), "still editable");
}
#[test]
#[allow(non_snake_case)]
fn staleSelectionResponseIgnored() {
    let mut s = state();
    s.select(Some(target("task-a")));
    let old = s.selection_epoch;
    s.begin(ticket("read", old, CodeMethod::CodeWorktreesRead))
        .unwrap();
    s.select(Some(target("task-b")));
    let e = CodeEvent::Completed {
        ticket: ticket("read", old, CodeMethod::CodeWorktreesRead),
        result: Ok(response(
            "read",
            CodeResult::CodeWorktreesRead(CodeData::Inline(CodeWorktrees {
                branch: Some("old".into()),
                head: None,
                dirty: false,
                items: CodeData::Inline(vec![]),
            })),
        )),
    };
    assert_eq!(s.apply(e), Err(CodeStateError::StaleSelection));
    assert!(s.worktrees.is_none());
    assert_eq!(s.pending_count(), 0);
    let stale = CodeEvent::Invalidated {
        generation: "g0".into(),
        revision: Revision(999),
    };
    assert_eq!(s.apply(stale), Err(CodeStateError::StaleGeneration));
}
#[test]
#[allow(non_snake_case)]
fn backgroundReceiptRetained() {
    let mut s = state();
    s.select(Some(target("task-a")));
    let epoch = s.selection_epoch;
    s.begin(ticket("rename", epoch, CodeMethod::CodeTaskRename))
        .unwrap();
    s.select(Some(target("task-b")));
    let receipt = MutationReceipt {
        operation_id: "rename".into(),
        method: CodeMethod::CodeTaskRename,
        target: Some(target("task-a")),
        outcome: CodeOutcome::Unknown,
        state_revision: Revision(9),
        value: None,
        error: Some(CodeError {
            code: CodeErrorCode::Unknown,
            message: "interrupted".into(),
        }),
    };
    s.apply(CodeEvent::Completed {
        ticket: ticket("rename", epoch, CodeMethod::CodeTaskRename),
        result: Ok(response("rename", CodeResult::CodeTaskRename(receipt))),
    })
    .unwrap();
    assert_eq!(s.receipts.len(), 1);
    assert_eq!(s.receipts[0].outcome, ReceiptOutcome::Unknown);
    assert_eq!(
        s.active.as_ref().unwrap().task_id.as_deref(),
        Some("task-b")
    );
    assert!(s.has_unknown());
    s.apply(CodeEvent::Invalidated {
        generation: "g1".into(),
        revision: Revision(10),
    })
    .unwrap();
    assert!(s.has_unknown());
}
#[test]
#[allow(non_snake_case)]
fn selectionPreservesOtherDraft() {
    let mut s = state();
    s.select(Some(target("task-a")));
    s.set_draft("unsaved a".into()).unwrap();
    s.select(Some(target("task-b")));
    s.set_draft("unsaved b".into()).unwrap();
    s.select(Some(target("task-a")));
    assert_eq!(s.draft(), "unsaved a");
    assert!(s.has_dirty_drafts());
}
#[test]
#[allow(non_snake_case)]
fn fullServiceQueueRejectsBeforeDispatch() {
    let mut s = state();
    for n in 0..32 {
        s.begin(ticket(&format!("read-{n}"), 0, CodeMethod::CodeSnapshot))
            .unwrap();
    }
    assert_eq!(
        s.begin(ticket("overflow", 0, CodeMethod::CodeSnapshot)),
        Err(CodeStateError::Busy)
    );
    assert_eq!(s.pending_count(), 32);
}
#[test]
#[allow(non_snake_case)]
fn shutdownDrainsReceipts() {
    let mut s = state();
    s.begin(ticket("change", 0, CodeMethod::CodeTaskRename))
        .unwrap();
    s.begin_close();
    assert!(!s.can_close());
    assert_eq!(
        s.begin(ticket("new", 0, CodeMethod::CodeSnapshot)),
        Err(CodeStateError::Closing)
    );
    s.apply(CodeEvent::Completed {
        ticket: ticket("change", 0, CodeMethod::CodeTaskRename),
        result: Err(CodeFailure::Unknown),
    })
    .unwrap();
    assert_eq!(s.pending_count(), 0);
    assert!(s.has_unknown());
    assert!(!s.can_close());
    assert_eq!(s.receipts[0].id, "change");
    let mut clean = state();
    clean
        .begin(ticket("read", 0, CodeMethod::CodeSnapshot))
        .unwrap();
    clean.begin_close();
    clean
        .apply(CodeEvent::Completed {
            ticket: ticket("read", 0, CodeMethod::CodeSnapshot),
            result: Err(CodeFailure::Disconnected),
        })
        .unwrap();
    assert!(clean.can_close());
}
fn response(id: &str, result: CodeResult) -> Box<CodeResponse> {
    Box::new(CodeResponse {
        protocol: 2,
        generation: "g1".into(),
        kind: "response".into(),
        request_id: id.into(),
        method: result.method(),
        result: Some(result),
        error: None,
    })
}
#[test]
fn forged_completion_does_not_retire_the_real_operation() {
    let mut s = state();
    s.begin(ticket("owned", 0, CodeMethod::CodeTaskRename))
        .unwrap();
    let forged = ticket("owned", 0, CodeMethod::CodeTaskFlags);
    assert_eq!(
        s.apply(CodeEvent::Completed {
            ticket: forged,
            result: Err(CodeFailure::Unknown)
        }),
        Err(CodeStateError::InvalidResponse)
    );
    assert_eq!(s.pending_count(), 1);
    assert!(s.receipts.is_empty());
}
#[test]
fn late_instruction_save_never_marks_a_newer_draft_clean() {
    let mut s = state();
    s.select(Some(target("task-a")));
    s.set_draft("submitted".into()).unwrap();
    s.set_draft("newer edit".into()).unwrap();
    s.confirm_draft(&target("task-a"), "submitted");
    assert_eq!(s.draft(), "newer edit");
    assert!(s.has_dirty_drafts());
    s.confirm_draft(&target("task-a"), "newer edit");
    assert!(!s.has_dirty_drafts());
}
#[test]
fn unknown_target_stays_blocked_for_mutation_even_after_a_snapshot_refresh() {
    let mut s = state();
    let owner = Some(target("task-a"));
    s.begin(ticket("unknown", 0, CodeMethod::CodeTaskRename))
        .unwrap();
    s.apply(CodeEvent::Completed {
        ticket: ticket("unknown", 0, CodeMethod::CodeTaskRename),
        result: Err(CodeFailure::Unknown),
    })
    .unwrap();
    assert!(s.busy(&owner));
    assert!(!s.busy(&Some(target("task-b"))));
}
#[test]
fn a_new_snapshot_owner_fences_older_selection_reads() {
    let mut s = state();
    s.begin(CodeTicket {
        id: "snapshot".into(),
        generation: "g1".into(),
        selection_epoch: 0,
        target: None,
        method: CodeMethod::CodeSnapshot,
        tasks_query: None,
    })
    .unwrap();
    let snapshot:CodeSnapshot=serde_json::from_value(serde_json::json!({"revision":"1","selection":"selection-1","active":{"projectId":"project-a","taskId":"task-a"},"projects":{"items":[],"nextCursor":null},"tasks":{"items":[],"nextCursor":null},"memories":"","workflows":[],"capabilities":{"fixture":true,"realProviders":false,"methods":[],"availability":{}}})).unwrap();
    s.apply(CodeEvent::Completed {
        ticket: CodeTicket {
            id: "snapshot".into(),
            generation: "g1".into(),
            selection_epoch: 0,
            target: None,
            method: CodeMethod::CodeSnapshot,
            tasks_query: None,
        },
        result: Ok(response(
            "snapshot",
            CodeResult::CodeSnapshot(CodeData::Inline(snapshot)),
        )),
    })
    .unwrap();
    assert_eq!(s.selection_epoch, 1);
}

fn apply_page_snapshot(state: &mut CodeViewState, id: &str, cursor: Option<&str>) {
    let snapshot:CodeSnapshot=serde_json::from_value(serde_json::json!({"revision":"1","selection":"selection","active":{"projectId":"project-a","taskId":"task-a"},"projects":{"items":[],"nextCursor":null},"tasks":{"items":[],"nextCursor":cursor},"memories":"","workflows":[],"capabilities":{"fixture":true,"realProviders":false,"methods":[],"availability":{}}})).unwrap();
    let ticket = CodeTicket {
        id: id.into(),
        generation: "g1".into(),
        selection_epoch: state.selection_epoch,
        target: state.active.clone(),
        method: CodeMethod::CodeSnapshot,
        tasks_query: None,
    };
    state.begin(ticket.clone()).unwrap();
    state
        .apply(CodeEvent::Completed {
            ticket,
            result: Ok(response(
                id,
                CodeResult::CodeSnapshot(CodeData::Inline(snapshot)),
            )),
        })
        .unwrap();
}
#[test]
fn archive_toggle_starts_fresh_and_snapshot_cannot_lend_its_false_filter_cursor() {
    let mut s = state();
    apply_page_snapshot(&mut s, "initial", Some("false-cursor"));
    let next = s.tasks_page_params(true).unwrap();
    assert!(!next.include_archived);
    assert_eq!(next.cursor.as_deref(), Some("false-cursor"));
    s.set_include_archived(true);
    assert!(s.tasks_page_params(true).is_none());
    let first = s.tasks_page_params(false).unwrap();
    assert!(first.include_archived);
    assert!(first.cursor.is_none());
    apply_page_snapshot(&mut s, "refresh", Some("another-false-cursor"));
    assert!(s.tasks_page_params(true).is_none());
    assert!(s.snapshot.as_ref().unwrap().tasks.items.is_empty());
    assert!(s.tasks_page_params(false).unwrap().include_archived);
}
#[test]
fn late_page_from_an_earlier_archive_filter_is_retired_without_replacing_rows() {
    let mut s = state();
    apply_page_snapshot(&mut s, "initial", None);
    let mut old = ticket(
        "old-visible-page",
        s.selection_epoch,
        CodeMethod::CodeTasksPage,
    );
    old.tasks_query = Some(CodeTasksQuery {
        project_id: Some("project-a".into()),
        include_archived: false,
    });
    s.begin(old.clone()).unwrap();
    s.set_include_archived(true);
    let page = CodePage {
        items: vec![],
        next_cursor: Some("old-false-cursor".into()),
    };
    assert_eq!(
        s.apply(CodeEvent::Completed {
            ticket: old,
            result: Ok(response(
                "old-visible-page",
                CodeResult::CodeTasksPage(CodeData::Inline(page))
            ))
        }),
        Err(CodeStateError::StaleSelection)
    );
    assert_eq!(s.pending_count(), 0);
    assert!(s.tasks_page_params(true).is_none());
}
#[test]
fn inclusive_page_keeps_its_exact_project_and_filter_for_the_next_cursor() {
    let mut s = state();
    apply_page_snapshot(&mut s, "initial", None);
    s.set_include_archived(true);
    let mut ticket = ticket("inclusive", s.selection_epoch, CodeMethod::CodeTasksPage);
    ticket.tasks_query = Some(CodeTasksQuery {
        project_id: Some("project-a".into()),
        include_archived: true,
    });
    s.begin(ticket.clone()).unwrap();
    let task:CodeTask=serde_json::from_value(serde_json::json!({"id":"archived-task","projectId":"project-a","title":"Archived","archived":true})).unwrap();
    s.apply(CodeEvent::Completed {
        ticket,
        result: Ok(response(
            "inclusive",
            CodeResult::CodeTasksPage(CodeData::Inline(CodePage {
                items: vec![CodeData::Inline(task)],
                next_cursor: Some("inclusive-cursor".into()),
            })),
        )),
    })
    .unwrap();
    let next = s.tasks_page_params(true).unwrap();
    assert!(next.include_archived);
    assert_eq!(next.project_id.as_deref(), Some("project-a"));
    assert_eq!(next.cursor.as_deref(), Some("inclusive-cursor"));
    assert!(
        matches!(&s.snapshot.as_ref().unwrap().tasks.items[0],CodeData::Inline(task) if task.archived==Some(true))
    );
}
#[test]
fn loaded_project_with_absent_or_inline_instructions_is_distinct_from_unknown_project() {
    let mut s = state();
    apply_page_snapshot(&mut s, "initial", None);
    assert!(s.selected_instructions().is_none());
    let project: CodeProject = serde_json::from_value(
        serde_json::json!({"id":"project-a","name":"Loaded project","scripts":[],"lessons":[]}),
    )
    .unwrap();
    s.snapshot.as_mut().unwrap().projects.items = vec![CodeData::Inline(project)];
    assert_eq!(s.selected_instructions(), Some(""));
    if let CodeData::Inline(p) = &mut s.snapshot.as_mut().unwrap().projects.items[0] {
        p.instructions = Some(CodeData::Inline("visible instructions".into()));
    }
    assert_eq!(s.selected_instructions(), Some("visible instructions"));
}
