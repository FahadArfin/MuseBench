use super::super::browser_termination::{
    BrowserTermination, Decision, ExitEvent, FailureReason, LocalCleanup, Phase, ProcessObservation,
};
use super::*;

fn armed() -> BrowserTermination {
    let mut core = BrowserTermination::default();
    core.arm(71, 42, ProcessObservation::Running);
    core
}
fn normal() -> ExitEvent {
    ExitEvent {
        browser_pid: 71,
        valid_source: true,
        normal: true,
        observed_phase: Phase::Closing,
    }
}

#[test]
fn ordinary_deadline_is_thirty_seconds_from_original_request() {
    let d = CloseDeadline::ordinary(1_000);
    assert_eq!(d.request_started_ms, 1_000);
    assert_eq!(d.deadline_ms, 31_000);
    assert_eq!(d.remaining(2_000), 29_000);
}
#[test]
fn native_teardown_receives_original_deadline_and_consumed_remaining_budget() {
    let d = CloseDeadline::ordinary(1_000);
    assert_eq!(d.native_deadline(29_000), 31_000);
    assert_eq!(d.remaining(29_000), 2_000);
    assert_eq!(d.native_deadline(30_999), 31_000);
    assert_eq!(d.native_deadline(99_000), 31_000);
}
#[test]
fn actual_five_point_two_second_exit_shape_is_accepted_only_with_all_core_gates() {
    let d = CloseDeadline::ordinary(1_000);
    let mut core = armed();
    core.begin_close(1_968, d.native_deadline(1_968), ProcessObservation::Running);
    assert_eq!(
        core.poll(6_970, LocalCleanup::Settled, ProcessObservation::Running),
        Decision::Pending
    );
    assert_eq!(
        core.poll(7_215, LocalCleanup::Settled, ProcessObservation::Running),
        Decision::Pending
    );
    core.event(normal());
    assert_eq!(
        core.poll(7_241, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::RemoveHandler
    );
    core.removal_finished(true);
    assert_eq!(
        core.poll(7_242, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Confirmed
    );
}
#[test]
fn exact_thirty_second_boundary_fences_actual_pending_core_before_late_receipts() {
    let d = CloseDeadline::ordinary(0);
    let mut core = armed();
    assert!(!dispatch_close_deadline(true, Some(d), 29_999, || core.expire_close_deadline()));
    assert_eq!(core.phase(), Phase::Armed);
    assert!(dispatch_close_deadline(true, Some(d), 30_000, || core.expire_close_deadline()));
    assert_eq!(core.phase(), Phase::Unknown);
    assert_eq!(core.failure_reason(), Some(FailureReason::Deadline));
    core.begin_close(30_001, 60_001, ProcessObservation::Running);
    core.event(normal());
    assert_eq!(
        core.poll(30_002, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
    assert_eq!(core.failure_reason(), Some(FailureReason::Deadline));
}
#[test]
fn same_dispatch_fences_each_late_preteardown_phase_without_native_admission() {
    for _phase in ["flushAwait", "finalLifecycle", "revoke"] {
        let mut core = armed();
        assert!(dispatch_close_deadline(
            true,
            Some(CloseDeadline::ordinary(100)),
            30_100,
            || core.expire_close_deadline()
        ));
        assert_eq!(core.phase(), Phase::Unknown);
        assert_eq!(core.failure_reason(), Some(FailureReason::Deadline));
    }
}
#[test]
fn no_pending_close_does_not_run_expiry_fence_and_missing_pending_budget_fails_closed() {
    assert!(!dispatch_close_deadline(
        false,
        Some(CloseDeadline::ordinary(0)),
        90_000,
        || panic!("not pending")
    ));
    let mut fenced = false;
    assert!(dispatch_close_deadline(true, None, 0, || fenced = true));
    assert!(fenced);
}
#[test]
fn fallback_stays_five_seconds_and_an_expired_budget_has_zero_remaining() {
    let d = CloseDeadline::fallback(500);
    assert_eq!(d.deadline_ms, 5_500);
    assert!(!d.expired(5_499));
    assert!(d.expired(5_500));
    assert_eq!(d.remaining(8_000), 0);
}
#[test]
fn overflow_cannot_wrap_a_deadline_into_a_new_time_window() {
    let d = CloseDeadline::ordinary(u64::MAX - 10);
    assert_eq!(d.deadline_ms, u64::MAX);
    assert_eq!(d.remaining(u64::MAX), 0);
    assert!(d.expired(u64::MAX));
}
#[test]
fn ordinary_failure_diagnostic_preserves_request_start_and_fixed_deadline() {
    let text = CloseDeadline::ordinary(111).append_diagnostic("{\"ticket\":7}".into());
    assert!(text.contains("\"ordinaryCloseRequestStartedMs\":111"));
    assert!(text.contains("\"ordinaryCloseDeadlineMs\":30111"));
}
#[test]
fn sticky_unknown_reason_is_not_replaced_by_outer_deadline() {
    let mut core = armed();
    core.fail();
    core.expire_close_deadline();
    assert_eq!(core.failure_reason(), Some(FailureReason::ExplicitAbandon));
    assert_eq!(core.phase(), Phase::Unknown);
}
#[test]
fn a_longer_ordinary_budget_does_not_substitute_for_any_native_gate() {
    let d = CloseDeadline::ordinary(0);
    for local in [LocalCleanup::Pending, LocalCleanup::Unknown] {
        let mut core = armed();
        core.begin_close(100, d.native_deadline(100), ProcessObservation::Running);
        core.event(normal());
        assert_ne!(
            core.poll(5_400, local, ProcessObservation::Exited(0)),
            Decision::Confirmed
        );
    }
    let mut core = armed();
    core.begin_close(100, d.native_deadline(100), ProcessObservation::Running);
    assert_ne!(
        core.poll(5_400, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Confirmed
    );
}

#[test]
fn original_deadline_applies_at_exact_boundary_even_with_complete_native_proof() {
    let d = CloseDeadline::ordinary(0);
    let mut core = armed();
    core.begin_close(
        29_000,
        d.native_deadline(29_000),
        ProcessObservation::Running,
    );
    core.event(normal());
    assert_eq!(
        core.poll(30_000, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
    assert_eq!(core.failure_reason(), Some(FailureReason::Deadline));
    assert!(!core.may_release_owners());
}
#[test]
fn fallback_core_keeps_its_original_five_second_boundary() {
    let d = CloseDeadline::fallback(500);
    let mut core = armed();
    core.begin_close(500, d.native_deadline(500), ProcessObservation::Running);
    assert_eq!(
        core.poll(5_499, LocalCleanup::Settled, ProcessObservation::Running),
        Decision::Pending
    );
    core.event(normal());
    assert_eq!(
        core.poll(5_500, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
    assert_eq!(core.failure_reason(), Some(FailureReason::Deadline));
}
#[test]
fn expiry_does_not_revoke_already_confirmed_release_authority() {
    let d = CloseDeadline::ordinary(0);
    let mut core = armed();
    core.begin_close(100, d.native_deadline(100), ProcessObservation::Running);
    core.event(normal());
    assert_eq!(
        core.poll(101, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::RemoveHandler
    );
    core.removal_finished(true);
    assert_eq!(
        core.poll(102, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Confirmed
    );
    core.expire_close_deadline();
    assert_eq!(core.phase(), Phase::Confirmed);
    assert!(core.may_release_owners());
}
