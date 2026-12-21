use super::*;
fn browser() -> BrowserEvidence {
    BrowserEvidence {
        phase: BrowserPhase::Unknown,
        pid: 71,
        creation_time: 42,
        normal_exit: false,
        handler_removed: false,
        signaled: true,
        query_unknown: false,
        exit_code: Some(0),
        hresult: None,
    }
}
fn local() -> LocalEvidence {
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
    }
}
fn close() -> CloseEvidence {
    CloseEvidence {
        native_teardown_started: true,
        revoke_confirmed: true,
        final_lifecycle_verified: true,
        saved_revision: Some(2),
        saved_sequence: Some(1),
        document_revision: Some(2),
        pending: 0,
        queued: 0,
    }
}
fn emit(
    log: &mut CloseFailureLog,
    ticket: u64,
    reason: &str,
    b: BrowserEvidence,
    l: LocalEvidence,
) -> String {
    let value = log.record(ticket, reason, b, l, close());
    assert!(
        value.is_some(),
        "the existing close failure must retain its discriminating evidence"
    );
    value.unwrap()
}
#[test]
fn retains_exact_safe_blocked_reason_and_missing_event_vs_exited_process() {
    let text = emit(
        &mut CloseFailureLog::default(),
        11,
        "Native editor cleanup is unconfirmed.",
        browser(),
        local(),
    );
    for expected in [
        "\"blockedReason\":\"Native editor cleanup is unconfirmed.\"",
        "\"normalExitObserved\":false",
        "\"processSignaled\":true",
        "\"localState\":\"settled\"",
        "\"nativeTeardownStarted\":true",
        "\"finalLifecycleVerified\":true",
        "\"savedRevision\":2",
        "\"browserPid\":71",
        "\"creationFileTimeUtc\":\"42\"",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
}

#[test]
fn filetime_identity_keeps_exact_decimal_digits_as_a_json_string() {
    let b = BrowserEvidence {
        creation_time: 134387274362251751,
        ..browser()
    };
    let text = emit(
        &mut CloseFailureLog::default(),
        11,
        "Native editor cleanup is unconfirmed.",
        b,
        local(),
    );
    assert!(text.contains("\"creationFileTimeUtc\":\"134387274362251751\""));
    assert!(!text.contains("\"creationFileTimeUtc\":134387274362251751"));
}
#[test]
fn live_process_with_normal_event_is_distinct_from_local_cleanup_pending() {
    let b = BrowserEvidence {
        normal_exit: true,
        signaled: false,
        exit_code: None,
        ..browser()
    };
    let l = LocalEvidence {
        state: LocalState::Pending,
        settled: false,
        pending_callbacks: 1,
        controller_owners: 1,
        child_retained: true,
        ..local()
    };
    let text = emit(
        &mut CloseFailureLog::default(),
        11,
        "Native editor cleanup is unconfirmed.",
        b,
        l,
    );
    for expected in [
        "\"normalExitObserved\":true",
        "\"processSignaled\":false",
        "\"localState\":\"pending\"",
        "\"pendingCallbacks\":1",
        "\"childRetained\":true",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
}
#[test]
fn duplicate_and_older_tickets_never_log_again() {
    let mut log = CloseFailureLog::default();
    emit(
        &mut log,
        11,
        "Native editor cleanup is unconfirmed.",
        browser(),
        local(),
    );
    for id in [11, 10, 0] {
        assert!(log
            .record(id, "ignored", browser(), local(), close())
            .is_none());
    }
    emit(
        &mut log,
        12,
        "Native editor cleanup is unconfirmed.",
        browser(),
        local(),
    );
    assert!(log
        .record(11, "ignored", browser(), local(), close())
        .is_none());
}
#[test]
fn unknown_reason_is_redacted_without_capability_path_or_source_bytes() {
    let reason =
        "bad token=SECRET header=Bearer SECRET C:\\private\\source.html document-content\n"
            .repeat(1000);
    let text = emit(
        &mut CloseFailureLog::default(),
        11,
        &reason,
        browser(),
        local(),
    );
    assert!(text
        .contains("\"blockedReason\":\"Unclassified editor close failure (details withheld).\""));
    for secret in [
        "SECRET",
        "Bearer",
        "private",
        "source.html",
        "document-content",
        "\\n",
    ] {
        assert!(!text.contains(secret));
    }
    assert!(text.is_ascii() && text.len() <= 2048);
}
#[test]
fn local_failures_keep_actual_numeric_hresult_and_do_not_look_settled() {
    let l = LocalEvidence {
        state: LocalState::Unknown,
        settled: false,
        abandoned_callbacks: 1,
        close_hresult: Some(-2147467259),
        destroy_hresult: Some(-2147024891),
        ..local()
    };
    let text = emit(
        &mut CloseFailureLog::default(),
        11,
        "Native editor cleanup is unconfirmed.",
        browser(),
        l,
    );
    for expected in [
        "\"localState\":\"unknown\"",
        "\"locallySettled\":false",
        "\"abandonedCallbacks\":1",
        "\"controllerCloseHresult\":-2147467259",
        "\"childDestroyHresult\":-2147024891",
    ] {
        assert!(text.contains(expected));
    }
}
#[test]
fn all_fixed_phases_and_maximum_numeric_fields_remain_bounded() {
    for phase in [
        BrowserPhase::Unbound,
        BrowserPhase::Armed,
        BrowserPhase::Closing,
        BrowserPhase::Confirmed,
        BrowserPhase::Unknown,
    ] {
        let b = BrowserEvidence {
            phase,
            pid: u32::MAX,
            creation_time: u64::MAX,
            exit_code: Some(u32::MAX),
            hresult: Some(i32::MIN),
            ..browser()
        };
        let l = LocalEvidence {
            pending_callbacks: usize::MAX,
            abandoned_callbacks: usize::MAX,
            controller_owners: usize::MAX,
            ..local()
        };
        let text = emit(
            &mut CloseFailureLog::default(),
            u64::MAX,
            "Native editor cleanup is unconfirmed.",
            b,
            l,
        );
        assert!(text.len() <= 2048 && text.is_ascii());
        assert!(!text.contains('\n') && !text.contains('\r'));
    }
}
