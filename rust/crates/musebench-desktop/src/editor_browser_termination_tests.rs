use super::*;

const PID: u32 = 71;
fn armed() -> BrowserTermination {
    let mut core = BrowserTermination::default();
    core.arm(PID, 42, ProcessObservation::Running);
    assert_eq!(core.phase(), Phase::Armed);
    core
}
fn closing() -> BrowserTermination {
    let mut core = armed();
    core.begin_close(10, 110, ProcessObservation::Running);
    assert_eq!(core.phase(), Phase::Closing);
    core
}
fn normal() -> ExitEvent {
    ExitEvent {
        browser_pid: PID,
        valid_source: true,
        normal: true,
        observed_phase: Phase::Closing,
    }
}
fn request_removal(core: &mut BrowserTermination) {
    core.event(normal());
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::RemoveHandler
    );
    assert!(!core.may_release_owners());
}

#[test]
fn local_close_success_with_live_browser_is_not_confirmed() {
    let mut core = closing();
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Running),
        Decision::Pending
    );
    assert!(!core.may_release_owners());
}
#[test]
fn signal_without_matching_group_event_remains_pending() {
    let mut core = closing();
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Pending
    );
}
#[test]
fn normal_group_event_still_requires_signaled_exact_handle() {
    let mut core = closing();
    core.event(normal());
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Running),
        Decision::Pending
    );
}
#[test]
fn confirmation_requires_successful_removal_and_a_later_health_check() {
    let mut core = closing();
    request_removal(&mut core);
    core.removal_finished(true);
    assert!(!core.may_release_owners());
    assert_eq!(
        core.poll(21, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Confirmed
    );
    assert!(core.may_release_owners());
}
#[test]
fn signaled_exit_code_259_is_termination_not_a_liveness_test() {
    let mut core = closing();
    core.event(normal());
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(259)),
        Decision::RemoveHandler
    );
    core.removal_finished(true);
    assert_eq!(
        core.poll(21, LocalCleanup::Settled, ProcessObservation::Exited(259)),
        Decision::Confirmed
    );
}
#[test]
fn initially_signaled_or_unknown_process_cannot_arm() {
    for process in [ProcessObservation::Exited(0), ProcessObservation::Unknown] {
        let mut core = BrowserTermination::default();
        core.arm(PID, 42, process);
        assert_eq!(core.phase(), Phase::Unknown);
        assert!(!core.may_release_owners());
    }
}
#[test]
fn exit_observed_while_armed_is_sticky_unknown_even_after_close_request() {
    let mut core = armed();
    core.event(ExitEvent {
        observed_phase: Phase::Armed,
        ..normal()
    });
    core.begin_close(10, 110, ProcessObservation::Running);
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
    assert!(!core.may_release_owners());
}
#[test]
fn queued_preclose_event_cannot_be_replayed_after_close_admission() {
    let mut core = closing();
    core.event(ExitEvent {
        observed_phase: Phase::Armed,
        ..normal()
    });
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
}
#[test]
fn preclose_handle_signal_cannot_be_reused_as_close_proof() {
    let mut core = armed();
    core.begin_close(10, 110, ProcessObservation::Exited(0));
    core.event(normal());
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
}
#[test]
fn foreign_pid_source_and_failure_event_each_fence_the_attempt() {
    for event in [
        ExitEvent {
            browser_pid: PID + 1,
            ..normal()
        },
        ExitEvent {
            valid_source: false,
            ..normal()
        },
        ExitEvent {
            normal: false,
            ..normal()
        },
    ] {
        let mut core = closing();
        core.event(event);
        assert_eq!(
            core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(0)),
            Decision::Unknown
        );
    }
}
#[test]
fn local_cleanup_unknown_and_native_query_failure_retain_owners() {
    let mut core = closing();
    core.event(normal());
    assert_eq!(
        core.poll(20, LocalCleanup::Unknown, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
    assert!(!core.may_release_owners());
    let mut core = closing();
    core.event(normal());
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Unknown),
        Decision::Unknown
    );
}
#[test]
fn absolute_deadline_is_not_reset_and_late_success_cannot_recover() {
    let mut core = closing();
    assert_eq!(
        core.poll(109, LocalCleanup::Pending, ProcessObservation::Running),
        Decision::Pending
    );
    assert_eq!(
        core.poll(110, LocalCleanup::Pending, ProcessObservation::Running),
        Decision::Unknown
    );
    core.begin_close(111, 999, ProcessObservation::Running);
    core.event(normal());
    core.removal_finished(true);
    assert_eq!(
        core.poll(112, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
}
#[test]
fn started_unbound_attempt_cannot_close_as_an_empty_browser() {
    let mut core = BrowserTermination::default();
    core.begin_close(10, 110, ProcessObservation::Running);
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
    assert!(!core.may_release_owners());
}
#[test]
fn removal_failure_cannot_release_owners() {
    let mut core = closing();
    request_removal(&mut core);
    core.removal_finished(false);
    assert_eq!(
        core.poll(21, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
    assert!(!core.may_release_owners());
}
#[test]
fn removal_time_duplicate_is_not_hidden_by_successful_unregister() {
    let mut core = closing();
    request_removal(&mut core);
    let mailbox = ExitMailbox::default();
    mailbox.publish(normal());
    core.removal_finished(true);
    mailbox.drain(&mut core);
    assert_eq!(
        core.poll(21, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
}
#[test]
fn mailbox_has_one_slot_and_overflow_is_sticky() {
    let mut core = closing();
    let mailbox = ExitMailbox::default();
    mailbox.publish(normal());
    mailbox.publish(normal());
    mailbox.drain(&mut core);
    assert_eq!(
        core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
    assert!(!core.may_release_owners());
}
#[test]
fn mailbox_send_failure_and_reentrant_borrow_failure_are_unknown() {
    for reentrant in [false, true] {
        let mut core = closing();
        let mailbox = ExitMailbox::default();
        if reentrant {
            let _held = mailbox.slot.borrow_mut();
            mailbox.publish(normal());
        } else {
            mailbox.fail();
        }
        mailbox.drain(&mut core);
        assert_eq!(
            core.poll(20, LocalCleanup::Settled, ProcessObservation::Exited(0)),
            Decision::Unknown
        );
    }
}
#[test]
fn pending_local_cleanup_is_not_confirmation() {
    let mut core = closing();
    core.event(normal());
    assert_eq!(
        core.poll(20, LocalCleanup::Pending, ProcessObservation::Exited(0)),
        Decision::Pending
    );
    assert!(!core.may_release_owners());
}
// Append to the actual production termination tests for this scaffold execution.
// Expected RED is absent new diagnostic cause, never changed cleanup behavior.
#[test]
fn actual_deadline_keeps_its_first_failure_cause_after_late_event_and_reclose() {
    let mut core = closing();
    assert_eq!(
        core.poll(109, LocalCleanup::Settled, ProcessObservation::Running),
        Decision::Pending
    );
    assert_eq!(
        core.poll(110, LocalCleanup::Settled, ProcessObservation::Running),
        Decision::Unknown
    );
    assert_eq!(
        core.failure_reason(),
        Some(FailureReason::Deadline),
        "actual original deadline must retain its diagnostic cause"
    );
    core.event(normal());
    core.begin_close(111, 999, ProcessObservation::Running);
    core.removal_finished(false);
    core.fail();
    assert_eq!(core.failure_reason(), Some(FailureReason::Deadline));
    assert!(!core.may_release_owners());
    assert_eq!(
        core.poll(112, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
}

#[test]
fn actual_native_query_and_local_receipt_failures_are_distinct() {
    for (local, process, reason) in [
        (
            LocalCleanup::Unknown,
            ProcessObservation::Running,
            FailureReason::LocalUnknown,
        ),
        (
            LocalCleanup::Settled,
            ProcessObservation::Unknown,
            FailureReason::ProcessUnknown,
        ),
    ] {
        let mut core = closing();
        assert_eq!(core.poll(20, local, process), Decision::Unknown);
        assert_eq!(core.failure_reason(), Some(reason));
        assert!(!core.may_release_owners());
    }
}

#[test]
fn actual_invalid_event_fields_retain_discriminating_first_causes() {
    for (event, reason) in [
        (
            ExitEvent {
                observed_phase: Phase::Armed,
                ..normal()
            },
            FailureReason::EventPhase,
        ),
        (
            ExitEvent {
                valid_source: false,
                ..normal()
            },
            FailureReason::EventSource,
        ),
        (
            ExitEvent {
                browser_pid: PID + 1,
                ..normal()
            },
            FailureReason::EventPid,
        ),
        (
            ExitEvent {
                normal: false,
                ..normal()
            },
            FailureReason::EventFailed,
        ),
    ] {
        let mut core = closing();
        core.event(event);
        core.fail();
        assert_eq!(core.phase(), Phase::Unknown);
        assert_eq!(core.failure_reason(), Some(reason));
    }
}

#[test]
fn actual_duplicate_event_and_unregister_failure_remain_separate() {
    let mut duplicate = closing();
    duplicate.event(normal());
    duplicate.event(normal());
    assert_eq!(
        duplicate.failure_reason(),
        Some(FailureReason::EventDuplicate)
    );
    let mut removal = closing();
    request_removal(&mut removal);
    removal.removal_finished(false);
    assert_eq!(
        removal.failure_reason(),
        Some(FailureReason::RemovalRejected)
    );
    assert!(!removal.may_release_owners());
}

#[test]
fn rejected_arm_close_and_unexpected_running_owner_exit_keep_causes() {
    let mut unbound = BrowserTermination::default();
    unbound.arm(0, 42, ProcessObservation::Running);
    assert_eq!(unbound.failure_reason(), Some(FailureReason::ArmRejected));
    let mut invalid_close = armed();
    invalid_close.begin_close(110, 110, ProcessObservation::Running);
    assert_eq!(
        invalid_close.failure_reason(),
        Some(FailureReason::CloseAdmissionRejected)
    );
    let mut unexpected = armed();
    assert_eq!(
        unexpected.poll(20, LocalCleanup::Pending, ProcessObservation::Exited(0)),
        Decision::Unknown
    );
    assert_eq!(
        unexpected.failure_reason(),
        Some(FailureReason::UnexpectedExit)
    );
}

#[test]
fn existing_explicit_fail_api_records_an_actual_typed_default() {
    let mut core = armed();
    core.fail();
    assert_eq!(core.failure_reason(), Some(FailureReason::ExplicitAbandon));
    core.begin_close(10, 110, ProcessObservation::Running);
    assert_eq!(core.failure_reason(), Some(FailureReason::ExplicitAbandon));
}
