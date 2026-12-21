use musebench_core::{code_protocol::*, runtime_state::*};
use serde_json::json;

fn runtime() -> CodeRuntimeSection {
    serde_json::from_value(json!({"status":"idle","sessionId":"s1","permissionVerified":true,"cleanup":"confirmed","transport":"exec","fullAccess":true,"effectiveFullAccess":false,"planning":true,"turnId":"turn1","sessionSeeded":false,"steeringSupported":true,"simulation":true,"liveVerified":false,"runOptions":{},"children":{"items":[],"truncated":false}})).unwrap()
}
fn queue() -> CodeQueueSection {
    serde_json::from_value(json!({"queueEnabled":true,"queuePaused":true,"queueHold":true,"items":[{"id":"q1","revision":9,"text":"retained","mode":"chat","files":[],"images":[],"annotations":[],"delivery":"unknown","runOptions":{}}]})).unwrap()
}
#[test]
#[allow(non_snake_case)]
fn unknownReceiptRetainsInput() {
    let mut state = RuntimeViewState::default();
    state.set_input("retain exact input".into());
    let input = state.begin_input("op1".into()).unwrap();
    state.finish_input("op1", RuntimeAdmission::Unknown);
    assert_eq!(state.input(), input);
    assert!(state.begin_input("op2".into()).is_err());
    state.set_input("explicitly revised input".into());
    assert!(state.begin_input("op2".into()).is_ok());
    state.finish_input("op2", RuntimeAdmission::Unknown);
    state.set_input("retain exact input".into());
    assert!(
        !state.input_admissible(),
        "An earlier unknown submission remains unresolved"
    );
}
#[test]
#[allow(non_snake_case)]
fn staleApprovalDisabled() {
    let mut state = RuntimeViewState::default();
    let mut r = runtime();
    r.pending = Some(serde_json::from_value(json!({"kind":"approval","sessionId":"s1","approvalId":"a1","revision":3,"availableChoices":[{"decisionToken":"decision1"}],"questions":[]})).unwrap());
    state.apply(r.clone());
    let identity = state.approval_identity("decision1").unwrap();
    r.session_id = Some("s2".into());
    state.apply(r);
    assert!(!state.approval_current(&identity));
    assert!(state.approval_identity("decision1").is_none());
}
#[test]
#[allow(non_snake_case)]
fn backgroundQueueHoldPreserved() {
    let mut state = QueueViewState::default();
    state.apply(queue());
    assert!(state.held());
    assert!(state.delivery_identity("q1").is_none());
    assert_eq!(state.edit_identity("q1").unwrap().revision, 9);
    // Selection hides this per-owner state; it never resets the background hold.
    let other = QueueViewState::default();
    assert!(!other.held());
    assert!(state.held());
}
#[test]
#[allow(non_snake_case)]
fn unknownCleanupDisablesReconnect() {
    let mut state = RuntimeViewState::default();
    let mut r = runtime();
    r.status = Some("unavailable".into());
    r.permission_verified = Some(false);
    r.cleanup = Some("unconfirmed".into());
    state.apply(r.clone());
    assert!(!state.can_connect());
    r.cleanup = Some("confirmed".into());
    state.apply(r);
    assert!(state.can_connect());
    assert!(!state.can_continue());
    assert_eq!(state.effective_access_label(), "Read only (planning)");
}
#[test]
#[allow(non_snake_case)]
fn lateSteerCannotAffectNewTurn() {
    let mut state = RuntimeViewState::default();
    let mut running = runtime();
    running.status = Some("running".into());
    state.apply(running);
    let turn = state.steer_identity().unwrap();
    let mut next = runtime();
    next.status = Some("running".into());
    next.turn_id = Some("turn2".into());
    state.apply(next);
    assert!(!state.steer_current(&turn));
}

#[test]
fn child_work_is_distinct_from_completed_root() {
    let mut state = RuntimeViewState::default();
    let mut r = runtime();
    r.status = Some("completed".into());
    r.children_busy = Some(true);
    r.child_work_pending = Some(1);
    state.apply(r.clone());
    assert!(!state.can_send());
    assert!(state.steer_identity().is_none());
    assert!(!state.recovery_cleanup_confirmed());
    r.children_busy = Some(false);
    r.child_work_pending = Some(0);
    state.apply(r);
    assert!(state.can_send());
    assert!(state.recovery_cleanup_confirmed());
}

#[test]
fn child_attempt_identity_tracks_latest_attempt_and_terminal_state() {
    let mut state = SessionActivityState::default();
    let children:CodeChildren=serde_json::from_value(json!({"items":[{"itemId":"workflow","kind":"workflow","revision":4,"status":"inProgress","actions":[],"children":[{"childId":"child","attempt":1,"status":"terminal","terminal":"failed"},{"childId":"child","attempt":2,"status":"running"}],"result":{}}],"truncated":false})).unwrap();
    state.apply_children("session1".into(), children.clone());
    let latest = ChildAttemptIdentity {
        child: state.child_identity("workflow").unwrap(),
        child_id: "child".into(),
        attempt: 2,
    };
    assert!(state.attempt_action_available(&latest, false));
    let mut old = latest.clone();
    old.attempt = 1;
    assert!(!state.attempt_current(&old));
    assert!(!state.attempt_action_available(&old, true));
    let mut children = children;
    let CodeData::Inline(rows) = &mut children.items else {
        panic!()
    };
    rows[0].status = "completed".into();
    state.apply_children("session1".into(), children);
    assert!(!state.attempt_action_available(&latest, false));
    let mut other = latest;
    other.child.session_id = "session2".into();
    assert!(!state.attempt_current(&other));
}
#[test]
fn capability_booleans_gate_questions_and_steering() {
    let mut state = RuntimeViewState::default();
    let mut r = runtime();
    r.steering_supported = Some(false);
    r.questions_supported = Some(false);
    r.pending=Some(serde_json::from_value(json!({"kind":"input","sessionId":"s1","userInputId":"input1","turnId":"turn1","revision":5,"availableChoices":[],"questions":[]})).unwrap());
    state.apply(r.clone());
    assert!(state.steer_identity().is_none());
    assert!(state.input_identity().is_none());
    r.questions_supported = Some(true);
    state.apply(r);
    assert_eq!(state.input_identity().unwrap().revision, 5);
}
#[test]
fn late_input_receipt_does_not_clear_revised_input() {
    let mut state = RuntimeViewState::default();
    state.set_input("original".into());
    state.begin_input("one".into()).unwrap();
    state.set_input("replacement".into());
    state.finish_input("foreign", RuntimeAdmission::Accepted);
    assert!(!state.input_admissible());
    state.finish_input("one", RuntimeAdmission::Accepted);
    assert_eq!(state.input(), "replacement");
    assert!(state.input_admissible());
    state.begin_input("two".into()).unwrap();
    state.finish_input("two", RuntimeAdmission::NotSent);
    assert_eq!(state.input(), "replacement");
    assert!(state.input_admissible());
}
#[test]
fn reviewer_slots_are_lifetime_and_reviewer_cannot_delegate() {
    let mut state = SessionActivityState::default();
    let mut session:CodeSessionSection=serde_json::from_value(json!({"nativeSession":{},"forkReceipts":[],"compactionReceipts":[],"inputReceipts":[],"steeringReceipts":[],"reviewChildren":[],"executionReceipts":[]})).unwrap();
    state.apply_session(session.clone());
    assert!(state.can_create_reviewer());
    session.review_children = CodeData::Inline(vec!["one".into(), "two".into(), "three".into()]);
    state.apply_session(session.clone());
    assert!(!state.can_create_reviewer());
    session.review_children = CodeData::Inline(vec![]);
    session.review_contract=Some(serde_json::from_value(json!({"parentTaskId":"parent","parentProjectId":"project","sourceRevision":"source","inputRevision":"input","role":"tests","question":"review","budget":"standard","createdAt":"fixture"})).unwrap());
    state.apply_session(session);
    assert!(!state.can_create_reviewer());
}
