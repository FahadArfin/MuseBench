use super::super::browser_termination::{BrowserTermination, Decision, Phase};
use super::*;
const PID: u32 = 55012;
const CREATED: u64 = 134387293069721352;
const EXITED: u64 = 134387293199721353;

fn timeline() -> Timeline {
    Timeline {
        close_admitted_ms: Some(100),
        deadline_ms: Some(5100),
        first_resumed_poll_ms: Some(110),
        last_local_unsettled_ms: Some(100),
        first_local_settled_ms: Some(120),
        failure_observed_ms: Some(5100),
        last_process_running_ms: Some(5100),
        first_process_exited_ms: None,
    }
}
fn event(now: u64, normal: bool) -> TimedEvent {
    TimedEvent {
        event: ExitEvent {
            browser_pid: PID,
            valid_source: true,
            normal,
            observed_phase: Phase::Unknown,
        },
        arrived_ms: now,
    }
}
fn input(now: u64, signaled: bool) -> ObservationInput {
    ObservationInput {
        sample_started_ms: now,
        now_ms: now,
        local: LocalCleanup::Settled,
        process: ProcessSample {
            observation: if signaled {
                ProcessObservation::Exited(0)
            } else {
                ProcessObservation::Running
            },
            creation_filetime: CREATED,
            exit_filetime: signaled.then_some(EXITED),
            query_win32_error: None,
            wait_result: Some(if signaled { 0 } else { 258 }),
        },
        callback: CallbackSnapshot::default(),
    }
}
fn observer() -> FailureObserver {
    let mut observer = FailureObserver::default();
    observer.bind(11, PID, CREATED, timeline());
    observer
}
fn matching(now: u64, normal: bool) -> CallbackSnapshot {
    CallbackSnapshot {
        first: Some(event(now, normal)),
        first_matching: Some(event(now, normal)),
        deliveries: 1,
        parse_failed: false,
    }
}

#[test]
fn local_settlement_bounds_and_failure_clock_are_first_writer_sticky() {
    let mut timing = Timeline::default();
    timing.admit_if_closing(Phase::Closing, 100, 5100, LocalCleanup::Pending);
    timing.resumed_poll(110);
    timing.local(130, LocalCleanup::Pending);
    timing.local(150, LocalCleanup::Settled);
    timing.failed(5100);
    timing.admit_if_closing(Phase::Closing, 9999, 99999, LocalCleanup::Pending);
    timing.resumed_poll(9999);
    timing.local(9999, LocalCleanup::Pending);
    timing.local(10000, LocalCleanup::Settled);
    timing.failed(10001);
    assert_eq!(
        timing,
        Timeline {
            close_admitted_ms: Some(100),
            deadline_ms: Some(5100),
            first_resumed_poll_ms: Some(110),
            last_local_unsettled_ms: Some(130),
            first_local_settled_ms: Some(150),
            failure_observed_ms: Some(5100),
            last_process_running_ms: None,
            first_process_exited_ms: None,
        }
    );
}

#[test]
fn failed_local_cleanup_can_settle_late_without_becoming_an_exact_close_timestamp() {
    let mut timing = Timeline::default();
    timing.admit_if_closing(Phase::Closing, 100, 5100, LocalCleanup::Pending);
    timing.local(5090, LocalCleanup::Pending);
    timing.failed(5100);
    timing.local(6000, LocalCleanup::Settled);
    assert_eq!(timing.last_local_unsettled_ms, Some(5090));
    assert_eq!(timing.first_local_settled_ms, Some(6000));
    assert_eq!(timing.deadline_ms, Some(5100));
    // The bracket [5090,6000] spans the deadline: it cannot prove browser-only delay.
    assert!(timing.last_local_unsettled_ms.unwrap() < timing.deadline_ms.unwrap());
    assert!(timing.first_local_settled_ms.unwrap() > timing.deadline_ms.unwrap());
}

#[test]
fn failed_observer_keeps_reading_local_receipt_until_late_settlement() {
    let mut diagnostic = FailureObserver::default();
    diagnostic.bind(
        11,
        PID,
        CREATED,
        Timeline {
            last_local_unsettled_ms: Some(5090),
            first_local_settled_ms: None,
            ..timeline()
        },
    );
    let mut pending = input(5200, false);
    pending.local = LocalCleanup::Pending;
    assert!(diagnostic.tick(pending).is_none());
    let mut settled = input(6000, true);
    settled.callback = matching(5900, true);
    let record = diagnostic
        .tick(settled)
        .expect("failed observer must retain late local settlement bounds");
    assert_eq!(record.timeline.last_local_unsettled_ms, Some(5200));
    assert_eq!(record.timeline.first_local_settled_ms, Some(6000));
    assert_eq!(record.timeline.deadline_ms, Some(5100));
}

#[test]
fn diagnostic_callback_slot_is_repeatably_readable_and_never_consumes_acceptance_mailbox() {
    let diagnostic = CallbackTrace::default();
    let mailbox = super::super::browser_termination::ExitMailbox::default();
    let receipt = event(6000, true);
    diagnostic.publish(receipt, PID);
    mailbox.publish(ExitEvent {
        observed_phase: Phase::Closing,
        ..receipt.event
    });
    let want = CallbackSnapshot {
        first: Some(receipt),
        first_matching: Some(receipt),
        deliveries: 1,
        parse_failed: false,
    };
    assert_eq!(diagnostic.snapshot(), want);
    assert_eq!(diagnostic.snapshot(), want);
    let mut core = BrowserTermination::default();
    core.arm(PID, CREATED, ProcessObservation::Running);
    core.begin_close(100, 5100, ProcessObservation::Running);
    mailbox.drain(&mut core);
    assert_eq!(
        core.poll(200, LocalCleanup::Settled, ProcessObservation::Exited(0)),
        Decision::RemoveHandler
    );
    assert!(!core.may_release_owners());
}

#[test]
fn foreign_event_and_parse_failure_do_not_hide_first_matching_failed_event() {
    let trace = CallbackTrace::default();
    let foreign = TimedEvent {
        event: ExitEvent {
            browser_pid: PID + 1,
            ..event(5200, true).event
        },
        arrived_ms: 5200,
    };
    trace.publish(foreign, PID);
    trace.parse_failed();
    let failed = event(6000, false);
    trace.publish(failed, PID);
    trace.publish(event(6100, true), PID);
    assert_eq!(
        trace.snapshot(),
        CallbackSnapshot {
            first: Some(foreign),
            first_matching: Some(failed),
            deliveries: 4,
            parse_failed: true,
        }
    );
}

#[test]
fn actual_core_stays_unknown_when_matching_late_diagnostic_becomes_terminal() {
    let mut core = BrowserTermination::default();
    core.arm(PID, CREATED, ProcessObservation::Running);
    core.begin_close(100, 5100, ProcessObservation::Running);
    assert_eq!(
        core.poll(5100, LocalCleanup::Settled, ProcessObservation::Running),
        Decision::Unknown
    );
    let mut diagnostic = observer();
    let mut sample = input(7000, true);
    sample.callback = matching(6900, true);
    let record = diagnostic
        .tick(sample)
        .expect("late actual matching event and exact signal must yield diagnostic evidence");
    assert_eq!(record.ticket, 11);
    assert_eq!(record.terminal, TerminalKind::MatchedEventAndSignal);
    assert_eq!(core.phase(), Phase::Unknown);
    assert!(!core.may_release_owners());
    assert_eq!(core.evidence(), (false, false));
    assert!(
        diagnostic.tick(sample).is_none(),
        "terminal evidence is once only"
    );
}

#[test]
fn late_event_and_signal_can_arrive_in_either_order() {
    for event_first in [true, false] {
        let mut diagnostic = observer();
        let mut first = input(6000, !event_first);
        if event_first {
            first.callback = matching(5990, true);
        }
        assert!(diagnostic.tick(first).is_none());
        let mut both = input(7000, true);
        both.callback = matching(if event_first { 5990 } else { 6990 }, true);
        assert_eq!(
            diagnostic
                .tick(both)
                .expect("both independent facts have now arrived")
                .terminal,
            TerminalKind::MatchedEventAndSignal
        );
    }
}

#[test]
fn signal_only_event_only_wrong_identity_and_query_failure_wait_for_cutoff() {
    for variant in 0..5 {
        let mut diagnostic = observer();
        let mut sample = input(6000, variant != 1);
        if variant != 0 {
            sample.callback = matching(5900, true);
        }
        match variant {
            2 => sample.process.creation_filetime += 1,
            3 => {
                sample.process.observation = ProcessObservation::Unknown;
                sample.process.query_win32_error = Some(5);
            }
            4 => {
                sample.callback.first_matching = None;
            }
            _ => {}
        }
        assert!(diagnostic.tick(sample).is_none());
        sample.now_ms = 35100;
        let terminal = diagnostic
            .tick(sample)
            .expect("fixed observation cutoff must be reported");
        assert_eq!(terminal.terminal, TerminalKind::Cutoff);
        assert_eq!(terminal.input, sample);
        assert!(!diagnostic.pending());
    }
}

#[test]
fn matching_failed_exit_is_reported_as_failed_without_synthetic_normal_evidence() {
    let mut diagnostic = observer();
    let mut sample = input(6000, true);
    sample.callback = matching(5900, false);
    let record = diagnostic
        .tick(sample)
        .expect("matching FAILED plus exact signal remains useful evidence");
    assert!(!record.input.callback.first_matching.unwrap().event.normal);
    assert_eq!(record.terminal, TerminalKind::MatchedEventAndSignal);
}

#[test]
fn original_ticket_and_timing_cannot_rebind_after_failure() {
    let mut diagnostic = observer();
    diagnostic.bind(12, PID + 1, CREATED + 1, Timeline::default());
    let mut sample = input(6000, true);
    sample.callback = matching(5900, true);
    let record = diagnostic
        .tick(sample)
        .expect("original follow-up remains active");
    assert_eq!(record.ticket, 11);
    assert_eq!(record.browser_pid, PID);
    assert_eq!(
        record.timeline,
        Timeline {
            first_process_exited_ms: Some(6000),
            ..timeline()
        }
    );
    diagnostic.bind(13, PID, CREATED, timeline());
    assert!(diagnostic.tick(sample).is_none());
}

#[test]
fn actual_failed_runtime_dispatch_reads_after_golden_unknown_without_acceptance_poll() {
    // GoldenWork's unknown flag is deliberately absent from the production seam:
    // its failure must not stop this existing runtime timer route.
    let mut diagnostic = observer();
    let mut sample = input(6000, true);
    sample.callback = matching(5900, true);
    let reads = std::cell::Cell::new(0);
    let record = dispatch_failed_runtime_tick(true, true, &mut diagnostic, || {
        reads.set(reads.get() + 1);
        sample
    })
    .expect("native_teardown_started+Blocked must still dispatch the retained original observer");
    assert_eq!(reads.get(), 1);
    assert_eq!(record.ticket, 11);
    assert!(
        dispatch_failed_runtime_tick(true, true, &mut diagnostic, || panic!(
            "terminal observer may not query native source again"
        ))
        .is_none()
    );
}

#[test]
fn open_nonstarted_or_unbound_dispatch_never_queries_original_handle() {
    for (started, blocked) in [(false, false), (false, true), (true, false)] {
        assert!(
            dispatch_failed_runtime_tick(started, blocked, &mut observer(), || panic!(
                "outside failed teardown route"
            ))
            .is_none()
        );
    }
    assert!(
        dispatch_failed_runtime_tick(true, true, &mut FailureObserver::default(), || panic!(
            "no bound failure ticket"
        ))
        .is_none()
    );
}

#[test]
fn diagnostic_serialization_keeps_exact_filetimes_and_fixed_output_bound() {
    let mut diagnostic = observer();
    let mut sample = input(35100, true);
    sample.process.query_win32_error = Some(u32::MAX);
    let value = diagnostic.tick(sample).expect("cutoff record");
    let text = format_followup(value);
    for literal in [
        "\"scope\":\"native-editor-close-followup\"",
        "\"ticket\":11",
        "\"creationFileTimeUtc\":\"134387293069721352\"",
        "\"exitFileTimeUtc\":\"134387293199721353\"",
        "\"terminal\":\"cutoff\"",
        "\"queryWin32Error\":4294967295",
    ] {
        assert!(text.contains(literal), "missing {literal}: {text}");
    }
    assert!(text.is_ascii() && text.len() <= 4096 && !text.contains('\n') && !text.contains('\r'));
}

#[test]
fn near_max_clock_does_not_wrap_diagnostic_cutoff_into_the_past() {
    let mut diagnostic = FailureObserver::default();
    diagnostic.bind(
        11,
        PID,
        CREATED,
        Timeline {
            failure_observed_ms: Some(u64::MAX - 100),
            ..timeline()
        },
    );
    assert!(diagnostic.tick(input(u64::MAX - 1, false)).is_none());
    assert_eq!(
        diagnostic
            .tick(input(u64::MAX, false))
            .expect("saturated fixed cutoff")
            .terminal,
        TerminalKind::Cutoff
    );
}

#[test]
fn same_pid_with_invalid_environment_source_cannot_end_followup_before_cutoff() {
    let trace = CallbackTrace::default();
    let invalid = TimedEvent {
        event: ExitEvent {
            valid_source: false,
            ..event(5900, true).event
        },
        arrived_ms: 5900,
    };
    trace.publish(invalid, PID);
    assert_eq!(trace.snapshot().first, Some(invalid));
    assert!(trace.snapshot().first_matching.is_none());
    let mut diagnostic = observer();
    let mut sample = input(6000, true);
    sample.callback = trace.snapshot();
    assert!(diagnostic.tick(sample).is_none());
    sample.now_ms = 35100;
    assert_eq!(
        diagnostic
            .tick(sample)
            .expect("invalid source must remain visible at cutoff")
            .terminal,
        TerminalKind::Cutoff
    );
}

#[test]
fn callback_invocation_count_includes_early_parse_failure_and_saturates() {
    let trace = CallbackTrace::default();
    trace.parse_failed();
    assert_eq!(
        trace.snapshot(),
        CallbackSnapshot {
            deliveries: 1,
            parse_failed: true,
            ..CallbackSnapshot::default()
        }
    );
    trace.deliveries.set(u32::MAX - 1);
    trace.publish(event(6000, true), PID);
    trace.parse_failed();
    assert_eq!(trace.snapshot().deliveries, u32::MAX);
    assert!(trace.snapshot().parse_failed);
    assert_eq!(trace.snapshot().first_matching, Some(event(6000, true)));
}

#[test]
fn injected_false_matching_slot_still_requires_matching_sender_and_exact_creation() {
    for invalid_source in [true, false] {
        let mut diagnostic = observer();
        let mut sample = input(6000, true);
        let mut receipt = event(5900, true);
        if invalid_source {
            receipt.event.valid_source = false;
        } else {
            receipt.event.browser_pid += 1;
        }
        sample.callback.first_matching = Some(receipt);
        assert!(diagnostic.tick(sample).is_none());
    }
}

#[test]
fn wait_signal_survives_native_query_failure_in_diagnostic_output() {
    let mut diagnostic = observer();
    let mut sample = input(35100, true);
    sample.process.observation = ProcessObservation::Unknown;
    sample.process.query_win32_error = Some(5);
    sample.process.exit_filetime = None;
    let record = diagnostic
        .tick(sample)
        .expect("query failure retained at cutoff");
    let text = format_followup(record);
    assert!(text.contains("\"processSignaled\":true"));
    assert!(text.contains("\"processQueryUnknown\":true"));
    assert!(text.contains("\"waitResult\":0"));
    assert!(text.contains("\"queryWin32Error\":5"));
}

#[test]
fn same_failure_record_keeps_typed_first_cause_and_bounded_observation_times() {
    use super::super::close_diagnostic::{
        BrowserEvidence, BrowserPhase, CloseEvidence, CloseFailureLog, LocalEvidence, LocalState,
    };
    let mut core = BrowserTermination::default();
    core.arm(PID, CREATED, ProcessObservation::Running);
    core.begin_close(100, 5100, ProcessObservation::Running);
    assert_eq!(
        core.poll(5100, LocalCleanup::Settled, ProcessObservation::Running),
        Decision::Unknown
    );
    let base = CloseFailureLog::default()
        .record(
            11,
            "Native editor cleanup is unconfirmed.",
            BrowserEvidence {
                phase: BrowserPhase::Unknown,
                pid: PID,
                creation_time: CREATED,
                normal_exit: false,
                handler_removed: false,
                signaled: false,
                query_unknown: false,
                exit_code: None,
                hresult: None,
            },
            LocalEvidence {
                state: LocalState::Settled,
                settled: true,
                pending_callbacks: 0,
                abandoned_callbacks: 0,
                controller_owners: 0,
                child_retained: false,
                future_dropped: true,
                close_hresult: None,
                destroy_hresult: None,
            },
            CloseEvidence {
                native_teardown_started: true,
                revoke_confirmed: true,
                final_lifecycle_verified: true,
                saved_revision: Some(2),
                saved_sequence: Some(1),
                document_revision: Some(2),
                pending: 0,
                queued: 0,
            },
        )
        .unwrap();
    let text = append_failure_timing(
        base,
        FailureTimingEvidence {
            reason: core.failure_reason(),
            timeline: timeline(),
            callback: CallbackSnapshot::default(),
        },
    );
    for literal in [
        "\"scope\":\"native-editor-close-failure\"",
        "\"browserFailureReason\":\"deadline\"",
        "\"closeAdmittedMs\":100",
        "\"deadlineMs\":5100",
        "\"firstResumedPollMs\":110",
        "\"lastLocalUnsettledMs\":100",
        "\"firstLocalSettledMs\":120",
        "\"failureObservedMs\":5100",
    ] {
        assert!(text.contains(literal), "missing {literal}: {text}");
    }
    assert!(text.ends_with('}') && text.is_ascii() && text.len() <= 4096);
    assert!(!core.may_release_owners());
}

#[test]
fn maximum_typed_followup_remains_fixed_ascii_without_newlines() {
    let maximum_timing = Timeline {
        close_admitted_ms: Some(u64::MAX),
        deadline_ms: Some(u64::MAX),
        first_resumed_poll_ms: Some(u64::MAX),
        last_local_unsettled_ms: Some(u64::MAX),
        first_local_settled_ms: Some(u64::MAX),
        failure_observed_ms: Some(u64::MAX),
        last_process_running_ms: Some(u64::MAX),
        first_process_exited_ms: Some(u64::MAX),
    };
    let max_event = TimedEvent {
        event: ExitEvent {
            browser_pid: u32::MAX,
            valid_source: false,
            normal: false,
            observed_phase: Phase::Unknown,
        },
        arrived_ms: u64::MAX,
    };
    let record = Followup {
        ticket: u64::MAX,
        browser_pid: u32::MAX,
        creation_filetime: u64::MAX,
        terminal: TerminalKind::Cutoff,
        input: ObservationInput {
            sample_started_ms: u64::MAX,
            now_ms: u64::MAX,
            local: LocalCleanup::Unknown,
            process: ProcessSample {
                observation: ProcessObservation::Exited(u32::MAX),
                creation_filetime: u64::MAX,
                exit_filetime: Some(u64::MAX),
                query_win32_error: Some(u32::MAX),
                wait_result: Some(u32::MAX),
            },
            callback: CallbackSnapshot {
                first: Some(max_event),
                first_matching: Some(max_event),
                deliveries: u32::MAX,
                parse_failed: true,
            },
        },
        timeline: maximum_timing,
    };
    let text = format_followup(record);
    assert!(text.is_ascii() && text.len() <= 4096 && !text.contains('\n') && !text.contains('\r'));
    assert!(text.contains("\"creationFileTimeUtc\":\"18446744073709551615\""));
    assert!(text.contains("\"exitFileTimeUtc\":\"18446744073709551615\""));
}

#[test]
fn process_exit_observation_bounds_survive_later_event_delivery() {
    let mut diagnostic = observer();
    assert!(diagnostic.tick(input(6000, false)).is_none());
    assert!(diagnostic.tick(input(6500, true)).is_none());
    let mut sample = input(7000, true);
    sample.callback = matching(6900, true);
    let record = diagnostic
        .tick(sample)
        .expect("late event ends diagnostic with the earlier exit observation bound");
    assert_eq!(record.timeline.last_process_running_ms, Some(6000));
    assert_eq!(record.timeline.first_process_exited_ms, Some(6500));
    assert_eq!(record.input.process.exit_filetime, Some(EXITED));
}

#[test]
fn process_sample_uses_query_start_as_running_lower_bound_and_query_end_as_exit_upper_bound() {
    let mut diagnostic = observer();
    let mut running = input(7000, false);
    running.sample_started_ms = 6000;
    assert!(diagnostic.tick(running).is_none());
    let mut exited = input(8000, true);
    exited.sample_started_ms = 7100;
    assert!(diagnostic.tick(exited).is_none());
    let mut final_sample = input(9000, true);
    final_sample.sample_started_ms = 8500;
    final_sample.callback = matching(8400, true);
    let record = diagnostic
        .tick(final_sample)
        .expect("terminal retains actual query brackets");
    assert_eq!(record.timeline.last_process_running_ms, Some(6000));
    assert_ne!(record.timeline.last_process_running_ms, Some(7000));
    assert_eq!(record.timeline.first_process_exited_ms, Some(8000));
    let text = format_followup(record);
    assert!(text.contains("\"sampleStartedMs\":8500"));
    assert!(text.contains("\"sampleCompletedMs\":9000"));
}

#[test]
fn diagnostic_cutoff_uses_same_clock_query_end_even_when_sample_started_before_cutoff() {
    let mut diagnostic = observer();
    let mut sample = input(35100, false);
    sample.sample_started_ms = 35099;
    let record = diagnostic
        .tick(sample)
        .expect("query end reaches fixed30s cutoff");
    assert_eq!(record.terminal, TerminalKind::Cutoff);
    assert_eq!(record.timeline.last_process_running_ms, Some(35099));
}

#[test]
fn rejected_actual_core_close_cannot_be_labeled_an_admitted_close() {
    for process in [ProcessObservation::Exited(0), ProcessObservation::Unknown] {
        let mut core = BrowserTermination::default();
        core.arm(PID, CREATED, ProcessObservation::Running);
        core.begin_close(100, 5100, process);
        assert_eq!(core.phase(), Phase::Unknown);
        let mut timing = Timeline::default();
        timing.admit_if_closing(core.phase(), 100, 5100, LocalCleanup::Pending);
        timing.process(90, 99, process);
        assert_eq!(timing, Timeline::default());
    }
    let mut accepted = BrowserTermination::default();
    accepted.arm(PID, CREATED, ProcessObservation::Running);
    accepted.begin_close(100, 5100, ProcessObservation::Running);
    let mut timing = Timeline::default();
    timing.admit_if_closing(accepted.phase(), 100, 5100, LocalCleanup::Pending);
    timing.process(90, 99, ProcessObservation::Running);
    assert_eq!(timing.close_admitted_ms, Some(100));
    assert_eq!(
        timing.last_process_running_ms,
        Some(90),
        "admission cannot replay the sample at a later timestamp"
    );
}
