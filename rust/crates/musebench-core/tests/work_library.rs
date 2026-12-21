#[allow(dead_code)]
#[path = "../../musebench-desktop/src/shared_budget.rs"]
mod shared_budget;
use musebench_core::{protocol::Revision, work_library::*, work_protocol::*};
use serde_json::json;
#[path = "../../musebench-desktop/src/work_service.rs"]
#[allow(dead_code)] // This integration target tests the same leaf mailbox without the GPUI binary.
mod work_service;
use work_service::*;

#[test]
fn bounded_channel_correlates_once_and_coalesces_invalidations() {
    let (h, e) = channel("g".into());
    let mut tickets = vec![];
    for _ in 0..32 {
        tickets.push(
            h.try_request(WorkRequest::LibraryRead(WorkLibraryRead::default()))
                .unwrap(),
        );
    }
    assert_eq!(
        h.try_request(WorkRequest::LibraryRead(WorkLibraryRead::default()))
            .unwrap_err(),
        WorkServiceError::Busy
    );
    for rev in 0..100 {
        e.invalidate(rev.to_string());
    }
    for _ in 0..32 {
        let c = e.try_recv().unwrap();
        e.complete(c.ticket, Ok(json!({"ok":true}))).unwrap();
    }
    let events = h.poll();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, WorkEvent::Completed { .. }))
            .count(),
        32
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, WorkEvent::Invalidated { .. }))
            .count(),
        1
    );
    assert_eq!(
        e.complete(tickets[0].clone(), Ok(json!({}))).unwrap_err(),
        WorkServiceError::Stale
    );
}
#[test]
fn close_reports_unknown_for_dispatched_mutation_and_rejects_queued_work() {
    let (h, e) = channel("g".into());
    let mutation = h
        .try_request(WorkRequest::ItemCommand(WorkItemCommand::Duplicate {
            item_id: "a".into(),
            title: None,
        }))
        .unwrap();
    e.try_recv().unwrap();
    let queued = h
        .try_request(WorkRequest::LibraryRead(WorkLibraryRead::default()))
        .unwrap();
    e.close();
    let events = h.poll();
    assert!(events.iter().any(|event|matches!(event,WorkEvent::Completed{ticket,result:Err(WorkServiceError::Unknown)}if ticket==&mutation)));
    assert!(events.iter().any(|event|matches!(event,WorkEvent::Completed{ticket,result:Err(WorkServiceError::Closed)}if ticket==&queued)));
    assert_eq!(
        h.try_request(WorkRequest::LibraryRead(WorkLibraryRead::default()))
            .unwrap_err(),
        WorkServiceError::Closed
    );
}

fn row(id: &str) -> serde_json::Value {
    json!({"id":id,"title":id,"kind":"document","documentVersion":2,"documentRevision":3})
}
fn page(rev: u64, ids: &[&str], next: Option<&str>) -> WorkLibraryPage {
    WorkLibraryPage {
        revision: Revision(rev),
        items: ids.iter().map(|id| row(id)).collect(),
        next_cursor: next.map(str::to_owned),
    }
}

#[test]
fn refresh_pages_preserve_selection_then_remove_deleted_selection() {
    let mut m = WorkLibraryModel::new("g");
    let t = m.refresh("", None, WorkSort::Updated);
    assert!(m.accept_page(&t, page(1, &["a", "b"], None)).is_ok());
    m.select("b").unwrap();
    let t = m.refresh("", None, WorkSort::Title);
    m.accept_page(&t, page(2, &["a"], Some("p2"))).unwrap();
    assert_eq!(m.selected.as_deref(), Some("b"));
    let t = m.next_page().unwrap();
    m.accept_page(&t, page(2, &["b"], None)).unwrap();
    assert_eq!(m.selected.as_deref(), Some("b"));
    let t = m.refresh("", None, WorkSort::Title);
    m.accept_page(&t, page(3, &["a"], None)).unwrap();
    assert_eq!(m.selected, None);
}
#[test]
fn stale_query_generation_and_revision_cannot_replace_current_rows() {
    let mut m = WorkLibraryModel::new("g");
    let old = m.refresh("old", None, WorkSort::Updated);
    let current = m.refresh("new", None, WorkSort::Updated);
    assert!(m.accept_page(&old, page(1, &["old"], None)).is_err());
    m.accept_page(&current, page(4, &["new"], Some("p")))
        .unwrap();
    let next = m.next_page().unwrap();
    assert!(m.accept_page(&next, page(5, &["wrong"], None)).is_err());
    assert_eq!(m.items[0].id, "new");
    m.reset_generation("h");
    assert!(m.accept_page(&current, page(6, &["stale"], None)).is_err());
    assert!(m.items.is_empty());
}
#[test]
fn malformed_pages_are_atomic_and_errors_and_empty_are_visible() {
    let mut m = WorkLibraryModel::new("g");
    let t = m.refresh("", None, WorkSort::Updated);
    let mut p = page(1, &["a", "a"], None);
    assert!(m.accept_page(&t, p.clone()).is_err());
    assert!(m.items.is_empty());
    p.items.clear();
    m.accept_page(&t, p).unwrap();
    assert_eq!(m.status(), "No Work items match.");
    let t = m.refresh("", None, WorkSort::Updated);
    m.fail(&t, "unavailable");
    assert_eq!(m.error.as_deref(), Some("unavailable"));
    assert!(!m.loading);
}
#[test]
fn legacy_selection_does_not_request_conversion() {
    let mut m = WorkLibraryModel::new("g");
    let t = m.refresh("", None, WorkSort::Updated);
    let mut p = page(1, &["legacy"], None);
    p.items[0]["documentVersion"] = json!(1);
    m.accept_page(&t, p).unwrap();
    assert!(m.items[0].legacy());
    assert!(matches!(
        m.select("legacy").unwrap(),
        WorkRequest::ItemCommand(WorkItemCommand::Select { .. })
    ));
}
#[test]
fn duplicate_requires_new_identity_and_templates_use_acknowledged_favorites() {
    let mut m = WorkLibraryModel::new("g");
    assert!(m.duplicate_result("a", &json!({"itemId":"a"})).is_err());
    assert_eq!(
        m.duplicate_result("a", &json!({"item":{"id":"b"}}))
            .unwrap(),
        "b"
    );
    m.accept_templates(
        &json!({"templates":[{"id":"t","title":"Template","kind":"document","favorite":true}]}),
    )
    .unwrap();
    assert_eq!(m.visible_templates("", true).len(), 1);
    assert!(matches!(
        m.favorite_template("t", false).unwrap(),
        WorkRequest::TemplatesCommand(_)
    ));
    assert!(m.templates[0].favorite);
}
#[test]
fn review_requires_current_scope_and_consumes_token_once() {
    let mut m = WorkLibraryModel::new("g");
    m.refresh("", None, WorkSort::Updated);
    let review = json!({"reviewToken":"opaque","report":{"name":"source.docx","format":"docx","limitations":["Fonts differ"],"warnings":[{"message":"Object omitted"}],"imported":{"surfaces":2,"nodes":3,"assets":1}}});
    m.set_review(&review, WorkKind::Document).unwrap();
    assert_eq!(m.review.as_ref().unwrap().warnings, vec!["Object omitted"]);
    assert_eq!(m.review.as_ref().unwrap().name, "source.docx");
    assert!(matches!(
        m.take_review(true, false).unwrap(),
        WorkRequest::ItemCommand(WorkItemCommand::ImportOffice {
            review_token: Some(_),
            accept: Some(true),
            ..
        })
    ));
    assert!(m.take_review(true, false).is_err());
    m.set_review(&review, WorkKind::Document).unwrap();
    m.refresh("new", None, WorkSort::Title);
    assert!(m.take_review(true, false).is_err());
}
#[test]
fn thousand_synthetic_summaries_page_without_duplicate_or_unbounded_cache() {
    let mut m = WorkLibraryModel::new("synthetic");
    let mut t = m.refresh("", None, WorkSort::Title);
    for n in 0..10 {
        let items = (n * 100..n * 100 + 100)
            .map(|i| row(&format!("synthetic-{i:04}")))
            .collect();
        m.accept_page(
            &t,
            WorkLibraryPage {
                revision: Revision(1),
                items,
                next_cursor: if n < 9 { Some(format!("p{n}")) } else { None },
            },
        )
        .unwrap();
        if n < 9 {
            t = m.next_page().unwrap();
        }
    }
    assert_eq!(m.items.len(), 1000);
    m.select("synthetic-0999").unwrap();
    assert_eq!(m.move_selection(-1).unwrap(), "synthetic-0998");
    assert!(m.next_page().is_none());
    assert!(m.retained_bytes() < 1024 * 1024);
}
#[test]
fn finance_sites_and_editor_routes_are_distinct() {
    assert_ne!(WorkNavigation::OpenFinance, WorkNavigation::OpenSites);
    assert_ne!(
        WorkNavigation::OpenEditor("a".into()),
        WorkNavigation::OpenFinance
    );
}
#[test]
fn thumbnail_grants_reject_foreign_scopes_and_arbitrary_urls() {
    assert!(ManagedThumbnail::new("g", "a", 3, "https://remote/image").is_err());
    let t = ManagedThumbnail::new("g", "a", 3, "opaque_token").unwrap();
    assert!(t.matches("g", "a", 3));
    assert!(!t.matches("g", "b", 3));
    assert!(!t.matches("h", "a", 3));
}

#[test]
fn refresh_removes_old_query_rows_before_the_next_response() {
    let mut model = WorkLibraryModel::new("g");
    let ticket = model.refresh("", None, WorkSort::Title);
    model.accept_page(&ticket, page(1, &["old"], None)).unwrap();
    model.select("old").unwrap();
    model.refresh("new", None, WorkSort::Title);
    assert!(model.items.is_empty());
    assert!(model.select("old").is_err());
    assert_eq!(model.selected.as_deref(), Some("old"));
}

#[test]
fn word_review_rejects_reference_mode_without_consuming_its_token() {
    let mut model = WorkLibraryModel::new("g");
    model.set_review(&json!({"reviewToken":"r","report":{"name":"source.docx","format":"docx","limitations":[],"warnings":[],"imported":{}}}),WorkKind::Document).unwrap();
    assert!(model.take_review(true, true).is_err());
    assert!(model.review.is_some());
    assert!(model.take_review(true, false).is_ok());
}

#[test]
fn large_source_loss_report_is_preserved_for_review() {
    let mut model = WorkLibraryModel::new("g");
    let report = json!({"name":"source.pptx","format":"pptx","originalAssetId":"original-asset","originalHash":"a".repeat(64),"limitations":["Fonts differ"],"warnings":(0..2000).map(|i|json!({"surfaceId":format!("slide-{i}"),"code":"object-omitted","severity":"warning","message":"Unsupported embedded source object is retained in the original Office file, but is not editable in this imported copy."})).collect::<Vec<_>>(),"imported":{"surfaces":100,"nodes":5,"assets":1}});
    model
        .set_review(
            &json!({"reviewToken":"r","report":report}),
            WorkKind::Slides,
        )
        .unwrap();
    assert_eq!(model.review.as_ref().unwrap().warnings.len(), 2000);
    assert_eq!(
        model.review.as_ref().unwrap().source_report["originalAssetId"],
        "original-asset"
    );
    assert_eq!(
        model.review.as_ref().unwrap().source_report["warnings"][4]["surfaceId"],
        "slide-4"
    );
}
