use musebench_core::{code_protocol::*, code_review::*, code_state::*};
use serde_json::json;
fn target(project: &str) -> Target {
    Target {
        project_id: project.into(),
        task_id: Some("chat".into()),
    }
}
fn state() -> CodeReviewState {
    let mut s = CodeReviewState::new("generation".into());
    s.transport.select(Some(target("project")));
    s
}
fn ticket(id: &str, method: CodeMethod, s: &CodeReviewState) -> CodeTicket {
    CodeTicket {
        id: id.into(),
        generation: "generation".into(),
        selection_epoch: s.transport.selection_epoch,
        target: s.transport.active.clone(),
        method,
        tasks_query: None,
    }
}
fn source(project: &str, revision: &str) -> ReviewBinding {
    ReviewBinding {
        target: target(project),
        revision: revision.into(),
        path: Some("note.txt".into()),
        before_hash: Some("a".repeat(64)),
        after_hash: Some("b".repeat(64)),
        checkpoint_id: Some("checkpoint".into()),
        run_id: None,
    }
}
fn complete(
    s: &mut CodeReviewState,
    t: CodeTicket,
    result: serde_json::Value,
) -> Result<(), CodeStateError> {
    let response=serde_json::from_value(json!({"protocol":2,"generation":"generation","kind":"response","requestId":t.id,"method":t.method,"result":result})).unwrap();
    s.apply(CodeReviewEvent::Service(CodeEvent::Completed {
        ticket: t,
        result: Ok(Box::new(response)),
    }))
}
fn review(s: &mut CodeReviewState, id: &str, revision: &str, check: serde_json::Value) {
    let t = ticket(id, CodeMethod::CodeTaskRead, s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: None,
    })
    .unwrap();
    complete(s,t,json!({"section":"review","target":{"projectId":"project","taskId":"chat"},"revision":"section-token","items":[{"revision":revision,"planApproved":true,"acceptedRevision":null,"previewRevision":null,"changes":[],"check":check,"checks":[],"checkpoints":[]}],"nextCursor":null})).unwrap();
}
fn admit_package_check(s: &mut CodeReviewState, id: &str, revision: &str) {
    let operation_id = format!("admit-{id}");
    let t = ticket(&operation_id, CodeMethod::CodeCheckRun, s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: None,
    })
    .unwrap();
    complete(s, t, json!({"operationId":operation_id,"method":"code.check.run","target":{"projectId":"project","taskId":"chat"},"outcome":"applied","stateRevision":"1","value":{"taskId":"chat","checkId":id,"revision":revision,"status":"running"}})).unwrap();
}
#[test]
#[allow(non_snake_case)]
fn wrongSourceCannotApply() {
    let mut s = state();
    let original = source("project", "first");
    s.apply(CodeReviewEvent::SelectSource(Some(original.clone())))
        .unwrap();
    let t = ticket("diff", CodeMethod::CodeReviewDiff, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: Some(original),
    })
    .unwrap();
    let mut different = source("project", "first");
    different.after_hash = Some("c".repeat(64));
    s.apply(CodeReviewEvent::SelectSource(Some(different)))
        .unwrap();
    assert_eq!(
        complete(
            &mut s,
            t,
            json!({"path":"note.txt","before":"old","after":"new","beforeHash":"a".repeat(64),"afterHash":"b".repeat(64)})
        ),
        Err(CodeStateError::StaleSelection)
    );
    assert!(s.diff.is_none());
    assert_eq!(s.transport.pending_count(), 0);
}
#[test]
#[allow(non_snake_case)]
fn lateCheckCannotValidateNewRevision() {
    let mut s = state();
    admit_package_check(&mut s, "late", "old");
    review(
        &mut s,
        "first",
        "new",
        json!({"id":"late","script":"check","status":"passed","revision":"old","exitCode":0,"log":"partial old output"}),
    );
    assert!(!s.eligibility().current_check_passed);
    assert!(!s.eligibility().accepted);
    assert_eq!(
        s.review.as_ref().unwrap().check.as_ref().unwrap().revision,
        "old"
    );
    admit_package_check(&mut s, "current", "new");
    review(
        &mut s,
        "second",
        "new",
        json!({"id":"current","script":"check","status":"passed","revision":"new","exitCode":0,"log":"passed"}),
    );
    assert!(s.eligibility().current_check_passed);
    assert!(!s.eligibility().accepted);
}
#[test]
#[allow(non_snake_case)]
fn binaryAndOmittedFilesNotRestorable() {
    let mut s = state();
    let binding = source("project", "first");
    s.apply(CodeReviewEvent::SelectSource(Some(binding.clone())))
        .unwrap();
    let t = ticket("checkpoint", CodeMethod::CodeReviewCheckpoint, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: Some(binding),
    })
    .unwrap();
    complete(&mut s,t,json!({"revision":"first","files":[{"path":"safe.txt","restorable":true},{"path":"binary.bin","binary":true,"restorable":true},{"path":"omitted.txt","omitted":true,"restorable":true},{"path":"unknown.txt"}],"operations":[]})).unwrap();
    assert_eq!(s.restorable_paths(), vec!["safe.txt".to_string()]);
}
#[test]
fn selection_change_preserves_unknown_mutation_without_applying_receipt_as_state() {
    let mut s = state();
    let t = ticket("accept", CodeMethod::CodeReviewAccept, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: None,
    })
    .unwrap();
    s.transport.select(Some(target("other")));
    s.apply(CodeReviewEvent::Service(CodeEvent::Completed {
        ticket: t,
        result: Err(CodeFailure::Unknown),
    }))
    .unwrap();
    assert_eq!(s.transport.receipts[0].outcome, ReceiptOutcome::Unknown);
    assert!(s.review.is_none());
    assert!(s.transport.has_unknown());
}
#[test]
fn source_pages_cannot_cross_checkpoint_or_revision() {
    for (revision, checkpoint) in [("other", "checkpoint"), ("first", "other")] {
        let mut s = state();
        let binding = source("project", "first");
        s.apply(CodeReviewEvent::SelectSource(Some(binding.clone())))
            .unwrap();
        let t = ticket("page", CodeMethod::CodeReviewFilePage, &s);
        s.apply(CodeReviewEvent::Begin {
            ticket: t.clone(),
            binding: Some(binding),
        })
        .unwrap();
        let mut next = source("project", revision);
        next.checkpoint_id = Some(checkpoint.into());
        s.apply(CodeReviewEvent::SelectSource(Some(next))).unwrap();
        assert_eq!(
            complete(
                &mut s,
                t,
                json!({"path":"note.txt","revision":"first","status":"complete","rows":[]})
            ),
            Err(CodeStateError::StaleSelection)
        );
        assert!(s.page.is_none());
    }
}
#[test]
fn close_is_fenced_until_real_pending_and_dirty_work_is_accounted_for() {
    let mut s = state();
    let t = ticket("check", CodeMethod::CodeCheckRun, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: None,
    })
    .unwrap();
    s.transport.begin_close();
    assert!(!s.transport.can_close());
    s.apply(CodeReviewEvent::Service(CodeEvent::Completed {
        ticket: t,
        result: Err(CodeFailure::Unknown),
    }))
    .unwrap();
    assert!(s.transport.has_unknown());
    assert!(!s.transport.can_close());
}
#[test]
fn diff_payload_hashes_must_match_requested_source() {
    let mut s = state();
    let binding = source("project", "first");
    s.apply(CodeReviewEvent::SelectSource(Some(binding.clone())))
        .unwrap();
    let t = ticket("diff", CodeMethod::CodeReviewDiff, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: Some(binding),
    })
    .unwrap();
    assert_eq!(
        complete(
            &mut s,
            t,
            json!({"path":"note.txt","before":"old","after":"forged","beforeHash":"a".repeat(64),"afterHash":"c".repeat(64)})
        ),
        Err(CodeStateError::InvalidResponse)
    );
    assert!(s.diff.is_none());
}
#[test]
fn foreign_target_cannot_select_source() {
    let mut s = state();
    assert_eq!(
        s.apply(CodeReviewEvent::SelectSource(Some(source(
            "foreign", "first"
        )))),
        Err(CodeStateError::StaleSelection)
    );
    assert!(s.source.is_none());
}
#[test]
fn restore_request_uses_only_reviewed_checkpoint_and_selected_text_paths() {
    let mut s = state();
    s.transport.selection = "selection-token".into();
    let binding = source("project", "first");
    s.apply(CodeReviewEvent::SelectSource(Some(binding.clone())))
        .unwrap();
    let t = ticket("checkpoint", CodeMethod::CodeReviewCheckpoint, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: Some(binding),
    })
    .unwrap();
    complete(&mut s,t,json!({"revision":"first","files":[{"path":"safe.txt","restorable":true},{"path":"binary.bin","binary":true,"restorable":true}],"operations":[]})).unwrap();
    assert!(s.restore_operation(vec!["binary.bin".into()]).is_err());
    assert!(s.restore_operation(vec!["missing.txt".into()]).is_err());
    assert!(s.restore_operation(vec![]).is_err());
    let CodeOperation::CodeCheckpointRestore(p) =
        s.restore_operation(vec!["safe.txt".into()]).unwrap()
    else {
        panic!("typed restore required")
    };
    assert_eq!(p.id, "checkpoint");
    assert_eq!(p.revision, "first");
    assert_eq!(p.expected.selection, "selection-token");
    assert_eq!(p.task_id, "chat");
    assert_eq!(p.paths, vec!["safe.txt"]);
}
#[test]
fn file_page_request_retains_exact_revision_and_run() {
    let mut s = state();
    let mut binding = source("project", "first");
    binding.checkpoint_id = None;
    binding.run_id = Some("run-id".into());
    s.apply(CodeReviewEvent::SelectSource(Some(binding)))
        .unwrap();
    let CodeOperation::CodeReviewFilePage(p) =
        s.file_page_operation(Some("opaque-cursor".into())).unwrap()
    else {
        panic!("typed page required")
    };
    assert_eq!(p.revision, "first");
    assert_eq!(p.run_id.as_deref(), Some("run-id"));
    assert_eq!(
        p.scope,
        musebench_core::code_protocol::CodeReviewFilePageParamsScope::Run
    );
    assert_eq!(p.path, "note.txt");
    assert_eq!(p.cursor.as_deref(), Some("opaque-cursor"));
}
#[test]
fn referenced_plan_is_not_editable_or_overwritten_with_a_placeholder() {
    let mut s = state();
    let t = ticket("summary-ref", CodeMethod::CodeTaskRead, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: None,
    })
    .unwrap();
    let reference = json!({"kind":"contentRef","bodyRef":"code-content:plan","encoding":"utf8","bytes":20000,"characters":20000,"hash":"a".repeat(64)});
    complete(&mut s,t,json!({"section":"summary","target":{"projectId":"project","taskId":"chat"},"revision":"section-token","items":[{"id":"chat","projectId":"project","title":"Fixture","plan":reference,"criteria":["criterion"]}],"nextCursor":null})).unwrap();
    assert!(s.editable_plan().is_none());
}
#[test]
fn invalidation_removes_displayed_acceptance_until_controller_review_refresh() {
    let mut s = state();
    let t = ticket("accepted", CodeMethod::CodeTaskRead, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: None,
    })
    .unwrap();
    complete(&mut s,t,json!({"section":"review","target":{"projectId":"project","taskId":"chat"},"revision":"section-token","items":[{"revision":"first","planApproved":true,"acceptedRevision":"first","previewRevision":"first","changes":[],"checks":[],"checkpoints":[]}],"nextCursor":null})).unwrap();
    assert!(s.eligibility().accepted);
    s.apply(CodeReviewEvent::Service(CodeEvent::Invalidated {
        generation: "generation".into(),
        revision: musebench_core::protocol::Revision(18446744073709551615),
    }))
    .unwrap();
    assert!(!s.eligibility().accepted);
    assert!(s.refresh_needed);
    assert_eq!(s.transport.revision.0, u64::MAX);
}
#[test]
fn delayed_inline_review_cannot_restore_invalidated_evidence() {
    let mut s = state();
    let evidence = |revision: &str, approved| json!({"section":"review","target":{"projectId":"project","taskId":"chat"},"revision":"section-token","items":[{"revision":revision,"planApproved":approved,"acceptedRevision":revision,"previewRevision":revision,"changes":[],"checks":[],"checkpoints":[]}],"nextCursor":null});
    let old = ticket("captured-A", CodeMethod::CodeTaskRead, &s);
    let later_old = ticket("later-captured-A", CodeMethod::CodeTaskRead, &s);
    for read in [&old, &later_old] {
        s.apply(CodeReviewEvent::Begin {
            ticket: read.clone(),
            binding: None,
        })
        .unwrap();
    }
    s.apply(CodeReviewEvent::Service(CodeEvent::Invalidated {
        generation: "generation".into(),
        revision: musebench_core::protocol::Revision(u64::MAX),
    }))
    .unwrap();
    assert_eq!(
        complete(&mut s, old, evidence("A", true)),
        Err(CodeStateError::StaleSelection),
        "captured inline evidence must be discharged without becoming current"
    );
    assert_eq!(s.transport.pending_count(), 1);
    assert!(!s.evidence_current);
    assert!(!s.eligibility().accepted);
    assert!(!s.eligibility().preview_inspected);
    assert!(!s.eligibility().plan_approved);
    assert!(s.refresh_needed);

    let fresh = ticket("fresh-B", CodeMethod::CodeTaskRead, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: fresh.clone(),
        binding: None,
    })
    .unwrap();
    complete(&mut s, fresh, evidence("B", true)).unwrap();
    assert!(s.evidence_current);
    assert!(s.eligibility().accepted);
    assert!(s.eligibility().preview_inspected);
    assert!(s.eligibility().plan_approved);
    assert_eq!(
        complete(&mut s, later_old, evidence("A", true)),
        Err(CodeStateError::StaleSelection)
    );
    assert_eq!(s.transport.pending_count(), 0);
    assert_eq!(s.review.as_ref().unwrap().revision, "B");
    assert!(s.eligibility().accepted);
    assert!(s.eligibility().plan_approved);
}
#[test]
fn delayed_inline_summary_cannot_replace_plan_after_invalidation() {
    let mut s = state();
    let old = ticket("old-summary", CodeMethod::CodeTaskRead, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: old.clone(),
        binding: None,
    })
    .unwrap();
    s.apply(CodeReviewEvent::Service(CodeEvent::Invalidated {
        generation: "generation".into(),
        revision: musebench_core::protocol::Revision(1),
    }))
    .unwrap();
    assert_eq!(
        complete(
            &mut s,
            old,
            json!({"section":"summary","target":{"projectId":"project","taskId":"chat"},"revision":"old-section","items":[{"id":"chat","projectId":"project","title":"Fixture","plan":"old plan","criteria":["old criterion"]}],"nextCursor":null})
        ),
        Err(CodeStateError::StaleSelection)
    );
    assert!(s.summary.is_none());
    assert_eq!(s.transport.pending_count(), 0);
}
#[test]
fn repeated_revision_invalidation_still_fences_a_pending_section() {
    let mut s = state();
    for id in ["first-read", "same-revision-read"] {
        let old = ticket(id, CodeMethod::CodeTaskRead, &s);
        s.apply(CodeReviewEvent::Begin {
            ticket: old.clone(),
            binding: None,
        })
        .unwrap();
        s.apply(CodeReviewEvent::Service(CodeEvent::Invalidated {
            generation: "generation".into(),
            revision: musebench_core::protocol::Revision(u64::MAX),
        }))
        .unwrap();
        assert_eq!(
            complete(
                &mut s,
                old,
                json!({"section":"review","target":{"projectId":"project","taskId":"chat"},"revision":"old-section","items":[{"revision":"old","planApproved":true,"acceptedRevision":"old","previewRevision":"old","changes":[],"checks":[],"checkpoints":[]}],"nextCursor":null})
            ),
            Err(CodeStateError::StaleSelection)
        );
        assert!(!s.evidence_current);
        assert_eq!(s.transport.pending_count(), 0);
    }
}
#[test]
fn referenced_validation_profile_is_not_replaced_by_an_empty_native_form() {
    let mut s = state();
    let t = ticket("snapshot-ref", CodeMethod::CodeSnapshot, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: None,
    })
    .unwrap();
    complete(&mut s,t,json!({"revision":"1","selection":"selected","active":{"projectId":"project","taskId":"chat"},"projects":{"items":[{"id":"project","name":"Fixture","scripts":[],"lessons":[],"validationScripts":{"kind":"contentRef","bodyRef":"code-content:profile","encoding":"json","bytes":20000,"characters":20000,"hash":"a".repeat(64)}}],"nextCursor":null},"tasks":{"items":[],"nextCursor":null},"memories":"","workflows":[],"capabilities":{"fixture":true,"realProviders":false,"methods":[],"availability":{}}})).unwrap();
    assert!(s.validation_scripts().is_none());
}
#[test]
fn portable_action_success_is_not_displayed_as_a_passing_package_check() {
    let mut s = state();
    review(
        &mut s,
        "action",
        "current",
        json!({"id":"action-check","status":"passed","revision":"current","exitCode":0,"log":"ACTION_PASSED"}),
    );
    assert!(!s.eligibility().current_check_passed);
}
#[test]
fn action_named_like_a_package_script_cannot_infer_package_check_provenance() {
    let mut s = state();
    let t = ticket("action-admission", CodeMethod::CodeActionsRun, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: None,
    })
    .unwrap();
    complete(&mut s,t,json!({"operationId":"action-admission","method":"code.actions.run","target":{"projectId":"project","taskId":"chat"},"outcome":"applied","stateRevision":"1","value":{"taskId":"chat","checkId":"action-check","actionId":"test","definitionRevision":"definition","status":"running"}})).unwrap();
    review(
        &mut s,
        "action-named-test",
        "current",
        json!({"id":"action-check","script":"test","status":"passed","revision":"current","exitCode":0,"log":"ACTION_PASSED"}),
    );
    assert!(!s.eligibility().current_check_passed);
}
#[test]
fn unknown_package_admission_does_not_promote_later_check_output() {
    let mut s = state();
    let t = ticket("lost-check-admission", CodeMethod::CodeCheckRun, &s);
    s.apply(CodeReviewEvent::Begin {
        ticket: t.clone(),
        binding: None,
    })
    .unwrap();
    s.apply(CodeReviewEvent::Service(CodeEvent::Completed {
        ticket: t,
        result: Err(CodeFailure::Unknown),
    }))
    .unwrap();
    review(
        &mut s,
        "later-review",
        "current",
        json!({"id":"check-with-lost-receipt","script":"test","status":"passed","revision":"current","exitCode":0,"log":"partial then passed"}),
    );
    assert!(!s.eligibility().current_check_passed);
    assert!(s.transport.has_unknown());
}
