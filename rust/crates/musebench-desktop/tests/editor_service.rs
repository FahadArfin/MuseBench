#[allow(dead_code)]
#[path = "../src/editor_service.rs"]
mod editor_service;
#[allow(dead_code)]
#[path = "../src/shared_budget.rs"]
mod shared_budget;
#[allow(dead_code)]
#[path = "../src/work_service.rs"]
mod work_service;
use editor_service::*;
use serde_json::json;

fn registration() -> EditorOperation {
    EditorOperation::Register {
        view_id: "view1".into(),
        navigation_epoch: 1,
        item_id: "item1".into(),
        methods: vec!["work.document.read".into()],
        commands: vec![],
    }
}
#[test]
fn editor_reserves_the_actor_budget_until_the_result_is_consumed() {
    let budget = shared_budget::SharedBudget::new();
    let (handle, endpoint) = channel_with_budget("g1".into(), budget.clone());
    let held: Vec<_> = (0..31).map(|_| budget.try_reserve(10).unwrap()).collect();
    let ticket = handle.submit(registration()).unwrap();
    assert!(matches!(
        handle.submit(registration()),
        Err(EditorServiceError::Busy)
    ));
    let command = endpoint.try_recv().unwrap();
    let frame = envelope(&command);
    assert_eq!(frame["kind"], "editor.native.request");
    assert_eq!(frame["domain"], "editor");
    assert_eq!(frame["method"], "register");
    assert_eq!(frame["params"]["viewId"], "view1");
    endpoint
        .complete_framed(ticket.clone(), Ok(json!({"registered":true})), Some(500))
        .unwrap();
    assert_eq!(budget.snapshot(), (32, 810));
    assert!(matches!(
        endpoint.complete_framed(ticket, Ok(json!({})), None),
        Err(EditorServiceError::Stale)
    ));
    assert!(matches!(
        handle.poll().as_slice(),
        [EditorEvent::Completed { result: Ok(_), .. }]
    ));
    assert_eq!(budget.snapshot(), (31, 310));
    drop(held);
}
#[test]
fn foreign_generation_cannot_complete_and_dispatched_mutation_is_unknown_on_disconnect() {
    let budget = shared_budget::SharedBudget::new();
    let (handle, endpoint) = channel_with_budget("g1".into(), budget);
    let sent = handle.submit(registration()).unwrap();
    endpoint.try_recv().unwrap();
    let queued = handle.submit(registration()).unwrap();
    assert!(matches!(
        endpoint.complete_framed(
            EditorTicket {
                generation: "old".into(),
                id: sent.id
            },
            Ok(json!({})),
            None
        ),
        Err(EditorServiceError::Stale)
    ));
    endpoint.close();
    let events = handle.poll();
    assert!(events.iter().any(|e|matches!(e,EditorEvent::Completed{ticket,result:Err(EditorServiceError::Unknown)} if ticket==&sent)));
    assert!(events.iter().any(|e|matches!(e,EditorEvent::Completed{ticket,result:Err(EditorServiceError::Closed)} if ticket==&queued)));
}
#[test]
fn abandoned_revoke_still_dispatches_and_retains_capacity_until_real_settlement() {
    let budget = shared_budget::SharedBudget::new();
    let (handle, endpoint) = channel_with_budget("g1".into(), budget.clone());
    let ticket = handle
        .submit(EditorOperation::Revoke {
            view_id: "view1".into(),
        })
        .unwrap();
    drop(handle);
    assert!(!endpoint.is_retired());
    endpoint.try_recv().unwrap();
    assert_eq!(budget.snapshot().0, 1);
    endpoint
        .complete_framed(ticket, Ok(json!({"revoked":true})), None)
        .unwrap();
    assert!(endpoint.is_retired());
    assert_eq!(budget.snapshot(), (0, 0));
}
#[test]
fn oversized_completed_mutation_fences_all_lanes_instead_of_claiming_failure() {
    let budget = shared_budget::SharedBudget::new();
    let (handle, endpoint) = channel_with_budget("g1".into(), budget.clone());
    let ticket = handle.submit(registration()).unwrap();
    endpoint.try_recv().unwrap();
    assert!(endpoint
        .complete_framed(ticket, Ok(json!({"text":"x".repeat(1024*1024)})), None)
        .is_err());
    assert!(budget.is_closed());
    assert!(matches!(
        handle.poll().as_slice(),
        [EditorEvent::Completed {
            result: Err(EditorServiceError::Unknown),
            ..
        }]
    ));
}

#[test]
fn reversible_shutdown_fence_drains_admitted_work_and_keeps_receipts_owned() {
    let budget = shared_budget::SharedBudget::new();
    let (handle, endpoint) = channel_with_budget("g1".into(), budget.clone());
    let ticket = handle.submit(registration()).unwrap();
    let retained = budget.snapshot();
    assert!(!endpoint.is_drained());
    endpoint.fence_admission();
    assert!(matches!(
        handle.submit(registration()),
        Err(EditorServiceError::Busy)
    ));
    assert_eq!(budget.snapshot(), retained);
    assert_eq!(endpoint.try_recv().unwrap().ticket, ticket);
    assert!(!endpoint.is_drained());
    endpoint
        .complete_framed(ticket, Ok(json!({"registered":true})), None)
        .unwrap();
    assert_eq!(budget.snapshot().0, 1);
    assert!(
        endpoint.is_drained(),
        "completed unread receipts retain capacity but work is settled"
    );
    endpoint.resume_admission();
    assert!(handle.submit(registration()).is_ok());
    assert!(!endpoint.is_drained());
    assert_eq!(handle.poll().len(), 1);
    assert_eq!(budget.snapshot().0, 1);
    endpoint.close();
    endpoint.resume_admission();
    assert!(matches!(
        handle.submit(registration()),
        Err(EditorServiceError::Closed)
    ));
}

fn callback(
    view: &str,
    bytes: usize,
) -> (
    musebench_core::editor::EditorSource,
    Box<musebench_core::editor::EditorRequest>,
) {
    let source = musebench_core::editor::EditorSource {
        generation: "g1".into(),
        view_id: view.into(),
        navigation_epoch: 1,
        url: musebench_core::editor::EDITOR_DOCUMENT_URL.into(),
        top_frame: true,
    };
    let request = musebench_core::editor::EditorRequest {
        generation: "g1".into(),
        view_id: view.into(),
        navigation_epoch: 1,
        item_id: "item1".into(),
        token: "a".repeat(43),
        request_id: "r1".into(),
        method: "editor.draft.chunk".into(),
        params: json!({"handle":"draft1","cursor":0,"text":"x".repeat(bytes)}),
    };
    (source, Box::new(request))
}

#[test]
fn admitted_callbacks_share_capacity_before_queueing_and_drain_through_the_fence() {
    let budget = shared_budget::SharedBudget::new();
    let (first, endpoint) = channel_with_budget("g1".into(), budget.clone());
    let (second, second_endpoint) = channel_with_budget("g1".into(), budget.clone());
    let (other_lane, other_endpoint) =
        work_service::channel_with_budget("g1".into(), budget.clone());
    for _ in 0..30 {
        other_lane
            .try_request(
                serde_json::from_value(json!({"method":"work.library.read","params":{}})).unwrap(),
            )
            .unwrap();
    }
    let other_bytes = budget.snapshot().1;
    let (source, request) = callback("view1", 128);
    let a = first.admit_callback(&source, request).unwrap();
    let (source, request) = callback("view2", 256);
    let b = second.admit_callback(&source, request).unwrap();
    let accepted = budget.snapshot();
    assert_eq!(accepted.0, 32);
    assert!(accepted.1 > other_bytes + 384);
    assert!(endpoint.try_recv().is_none());
    assert!(!endpoint.is_drained());
    assert!(!second_endpoint.is_drained());
    let (source, request) = callback("view1", 1);
    assert!(matches!(
        first.admit_callback(&source, request),
        Err(EditorServiceError::Busy)
    ));
    assert_eq!(budget.snapshot(), accepted);
    endpoint.fence_admission();
    let ticket = first.submit_admitted(a).unwrap();
    assert_eq!(
        budget.snapshot(),
        accepted,
        "queue transfer must not reserve twice"
    );
    let command = endpoint.try_recv().unwrap();
    assert_eq!(command.ticket, ticket);
    let first_bytes = serde_json::to_vec(&envelope(&command)).unwrap().len() + 4;
    drop(command);
    assert_eq!(budget.snapshot(), accepted, "dispatch retains ownership");
    endpoint
        .complete_framed(ticket, Ok(json!({})), Some(64))
        .unwrap();
    assert_eq!(budget.snapshot(), (32, accepted.1 - first_bytes + 64));
    assert!(endpoint.is_drained());
    assert_eq!(first.poll().len(), 1);
    assert_eq!(budget.snapshot(), (31, accepted.1 - first_bytes));
    drop(b);
    assert!(second_endpoint.is_drained());
    assert_eq!(budget.snapshot(), (30, other_bytes));
    for _ in 0..30 {
        let command = other_endpoint.try_recv().unwrap();
        other_endpoint
            .complete(command.ticket, Ok(json!({})))
            .unwrap();
    }
    assert_eq!(other_lane.poll().len(), 30);
    drop(other_lane);
    assert_eq!(budget.snapshot(), (0, 0));
}

#[test]
fn closing_endpoint_keeps_externally_held_callback_bytes_reserved_until_drop() {
    let budget = shared_budget::SharedBudget::new();
    let (handle, endpoint) = channel_with_budget("g1".into(), budget.clone());
    let (source, request) = callback("view1", 65536);
    let admitted = handle.admit_callback(&source, request).unwrap();
    let accepted = budget.snapshot();
    endpoint.close();
    assert_eq!(budget.snapshot(), accepted);
    assert!(!endpoint.is_drained());
    drop(admitted);
    assert_eq!(budget.snapshot(), (0, 0));
    assert!(endpoint.is_drained());
}
