// Captured coordinator lineage and synthetic local times; no host cleanup or READY authority.
use musebench_platform::profile::PhaseReceiptSlot as Slot;

fn terminal_owner() -> (
    std::path::PathBuf,
    Rc<RefCell<MeasurementRunOwner>>,
    OwnerGuard,
    Instant,
) {
    let (folder, profile) = standalone_profile_fixture();
    let p = plan("diagnostic30s-code-active120");
    let mut b = binding(&p);
    b.source_pid = 39092;
    b.plan_file_sha256 = "cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c".into();
    let transport = MeasurementTransport::synthetic(profile.clone(), p.clone(), b).unwrap();
    let ledger = MeasurementLedger::new(
        p,
        PhaseOwner {
            id: "synthetic-app".into(),
            generation: "synthetic-app-generation".into(),
            phase_id: "synthetic-phase".into(),
        },
        0,
    )
    .unwrap();
    let origin = Instant::now();
    let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_fixture(
        profile, transport, ledger, origin,
    )));
    let guard = OwnerGuard(owner.clone());
    let limit = Duration::from_secs(2);
    captured_source_file(&folder, "armed", POST_ARMED);
    owner
        .borrow_mut()
        .read_slot_fixture(Slot::Armed, origin, origin + limit)
        .unwrap();
    owner
        .borrow_mut()
        .publish_captured_ready_fixture(POST_READY.as_bytes(), origin, origin + limit)
        .unwrap();
    captured_source_file(&folder, "active", POST_ACTIVE);
    owner
        .borrow_mut()
        .read_slot_fixture(Slot::Active, origin, origin + limit)
        .unwrap();
    owner
        .borrow_mut()
        .captured_started_fixture(POST_STARTED.as_bytes(), origin, origin + limit)
        .unwrap();
    for (name, slot, raw) in [
        ("checkpoint-00", Slot::Checkpoint(0), POST_CHECK0),
        ("checkpoint-01", Slot::Checkpoint(1), POST_CHECK1),
    ] {
        captured_source_file(&folder, name, raw);
        owner
            .borrow_mut()
            .read_slot_fixture(slot, origin, origin + limit)
            .unwrap();
    }
    let end = origin + Duration::from_secs(30);
    owner
        .borrow_mut()
        .captured_ended_fixture(POST_ENDED.as_bytes(), end, end + limit)
        .unwrap();
    for (name, slot, raw) in [
        ("checkpoint-02", Slot::Checkpoint(2), POST_CHECK2),
        ("guard", Slot::Guard, POST_GUARD),
        ("terminal", Slot::Terminal, POST_TERMINAL),
    ] {
        captured_source_file(&folder, name, raw);
        owner
            .borrow_mut()
            .read_slot_fixture(slot, end, end + limit)
            .unwrap();
    }
    owner.borrow_mut().sync_source_fixture().unwrap();
    assert_eq!(
        owner.borrow().source_terminal_fixture().as_deref(),
        Some(hash(POST_TERMINAL.as_bytes()).as_str())
    );
    (folder, owner, guard, end)
}

#[test]
fn source_close_driver_polls_missing_marker_then_admits_exact_captured_record() {
    let (folder, owner, guard, now) = terminal_owner();
    let deadline = now + Duration::from_secs(2);
    owner
        .borrow_mut()
        .begin_source_close_fixture(now, deadline)
        .unwrap();
    let wall = Instant::now() + Duration::from_secs(2);
    owner.borrow_mut().poll_source_close_fixture(now).unwrap();
    while owner.borrow().worker_snapshot_fixture().operation_pending {
        owner.borrow_mut().poll_source_close_fixture(now).unwrap();
        assert!(
            Instant::now() < wall,
            "actual missing-marker read must settle"
        );
        std::thread::yield_now();
    }
    assert!(owner.borrow().source_closed_fixture().is_none());
    assert_eq!(
        owner.borrow().worker_snapshot_fixture().state,
        crate::continuation_measurement_transport::State::Terminal
    );
    assert!(
        musebench_platform::profile::PilotProfile::open(&folder, &folder.join("profiles/run"))
            .is_err()
    );
    captured_source_file(&folder, "source-closed", POST_CLOSED);
    while owner.borrow().source_closed_fixture().is_none() {
        owner.borrow_mut().poll_source_close_fixture(now).unwrap();
        assert!(
            Instant::now() < wall,
            "actual fixed-worker source close must settle"
        );
        std::thread::yield_now();
    }
    assert_eq!(
        owner.borrow().source_closed_fixture().as_deref(),
        Some(hash(POST_CLOSED.as_bytes()).as_str())
    );
    assert!(
        owner.borrow().overall_pending_fixture(),
        "source close is not global acceptance"
    );
    loop {
        let result = owner.borrow_mut().retire_after_source_drain(now);
        match result {
            Ok(true) => break,
            Ok(false) => {}
            Err(e) => panic!("actual join failed: {e}"),
        }
        assert!(Instant::now() < wall, "actual worker join timed out");
        std::thread::yield_now();
    }
    assert!(!owner.borrow().worker_snapshot_fixture().retains_worker);
    drop(guard);
}

#[test]
fn source_close_driver_retains_single_gated_read_and_original_deadline() {
    let (_folder, owner, guard, now) = terminal_owner();
    let deadline = now + Duration::from_secs(2);
    owner
        .borrow_mut()
        .begin_source_close_fixture(now, deadline)
        .unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release = ReleaseOnDrop(Some(release_tx));
    owner.borrow_mut().gate_next_fixture(entered_tx, release_rx);
    owner.borrow_mut().poll_source_close_fixture(now).unwrap();
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("actual close read enters gate");
    assert_eq!(owner.borrow().pending_deadline_fixture(), Some(deadline));
    for _ in 0..4 {
        owner
            .borrow_mut()
            .poll_source_close_fixture(now + Duration::from_millis(1))
            .unwrap();
        assert!(owner.borrow().worker_snapshot_fixture().operation_pending);
        assert_eq!(owner.borrow().pending_deadline_fixture(), Some(deadline));
    }
    assert!(
        owner
            .borrow_mut()
            .begin_source_close_fixture(now, deadline + Duration::from_secs(1))
            .is_err(),
        "original bound cannot be renewed"
    );
    assert_eq!(owner.borrow().pending_deadline_fixture(), Some(deadline));
    drop(release);
    drop(guard);
}

#[test]
fn source_close_timeout_keeps_pending_worker_and_does_not_admit_late_record() {
    let (folder, owner, guard, now) = terminal_owner();
    let deadline = now + Duration::from_secs(2);
    owner
        .borrow_mut()
        .begin_source_close_fixture(now, deadline)
        .unwrap();
    captured_source_file(&folder, "source-closed", POST_CLOSED);
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let release = ReleaseOnDrop(Some(release_tx));
    owner.borrow_mut().gate_next_fixture(entered_tx, release_rx);
    owner.borrow_mut().poll_source_close_fixture(now).unwrap();
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("actual close read enters gate");
    owner
        .borrow_mut()
        .poll_source_close_fixture(deadline)
        .unwrap();
    assert!(owner
        .borrow_mut()
        .poll_source_close_fixture(deadline + Duration::from_nanos(1))
        .is_err());
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    assert!(owner.borrow().worker_snapshot_fixture().operation_pending);
    assert!(owner.borrow().worker_snapshot_fixture().retains_worker);
    drop(release);
    let wall = Instant::now() + Duration::from_secs(2);
    while owner.borrow().worker_snapshot_fixture().operation_pending {
        let _ = owner
            .borrow_mut()
            .poll_source_close_fixture(deadline + Duration::from_nanos(1));
        assert!(
            Instant::now() < wall,
            "late actual worker result must settle"
        );
        std::thread::yield_now();
    }
    assert!(
        owner.borrow().source_closed_fixture().is_none(),
        "late completion cannot admit close success"
    );
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    drop(guard);
}

#[test]
fn source_close_idle_timeout_cannot_be_reversed_by_an_earlier_tick() {
    let (_folder, owner, guard, now) = terminal_owner();
    let deadline = now + Duration::from_secs(2);
    owner
        .borrow_mut()
        .begin_source_close_fixture(now, deadline)
        .unwrap();
    assert!(owner
        .borrow_mut()
        .poll_source_close_fixture(deadline + Duration::from_nanos(1))
        .is_err());
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    assert!(!owner.borrow().worker_snapshot_fixture().operation_pending);
    assert!(
        owner
            .borrow_mut()
            .poll_source_close_fixture(now + Duration::from_millis(1))
            .is_err(),
        "earlier tick cannot reopen a timed-out close"
    );
    assert!(
        !owner.borrow().worker_snapshot_fixture().operation_pending,
        "no post-timeout source read may be enqueued"
    );
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    drop(guard);
}

#[test]
fn source_close_idle_clock_rollback_cannot_be_reversed_by_a_later_tick() {
    let (_folder, owner, guard, now) = terminal_owner();
    let deadline = now + Duration::from_secs(2);
    let later = now + Duration::from_millis(1);
    owner
        .borrow_mut()
        .begin_source_close_fixture(now, deadline)
        .unwrap();
    owner.borrow_mut().poll_source_close_fixture(later).unwrap();
    let wall = Instant::now() + Duration::from_secs(2);
    while owner.borrow().worker_snapshot_fixture().operation_pending {
        owner.borrow_mut().poll_source_close_fixture(later).unwrap();
        assert!(
            Instant::now() < wall,
            "actual missing-marker read must settle"
        );
        std::thread::yield_now();
    }
    assert!(owner.borrow_mut().poll_source_close_fixture(now).is_err());
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    assert!(!owner.borrow().worker_snapshot_fixture().operation_pending);
    assert!(
        owner
            .borrow_mut()
            .poll_source_close_fixture(later + Duration::from_millis(1))
            .is_err(),
        "later tick cannot reopen a rolled-back close"
    );
    assert!(
        !owner.borrow().worker_snapshot_fixture().operation_pending,
        "no post-rollback source read may be enqueued"
    );
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    drop(guard);
}

#[test]
fn admitted_source_close_survives_later_deadline_but_not_clock_rollback() {
    let (folder, owner, guard, now) = terminal_owner();
    let deadline = now + Duration::from_secs(2);
    owner
        .borrow_mut()
        .begin_source_close_fixture(now, deadline)
        .unwrap();
    captured_source_file(&folder, "source-closed", POST_CLOSED);
    let wall = Instant::now() + Duration::from_secs(2);
    while owner.borrow().source_closed_fixture().is_none() {
        owner.borrow_mut().poll_source_close_fixture(now).unwrap();
        assert!(Instant::now() < wall, "actual close read must settle");
        std::thread::yield_now();
    }
    let closed = owner.borrow().source_closed_fixture().unwrap();
    owner
        .borrow_mut()
        .poll_source_close_fixture(deadline + Duration::from_nanos(1))
        .expect("already admitted source evidence does not expire");
    assert_eq!(
        owner.borrow().source_closed_fixture().as_deref(),
        Some(closed.as_str())
    );
    assert!(owner.borrow().overall_pending_fixture());
    assert!(
        owner.borrow_mut().poll_source_close_fixture(now).is_err(),
        "real local clock rollback remains unknown"
    );
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    assert_eq!(
        owner.borrow().source_closed_fixture().as_deref(),
        Some(closed.as_str()),
        "raw source evidence remains immutable"
    );
    drop(guard);
}

#[test]
fn source_close_begin_rejects_instant_before_original_owner_clock() {
    let (_folder, owner, guard, end) = terminal_owner();
    owner
        .borrow_mut()
        .poll_owner_fixture(end + Duration::from_millis(1))
        .unwrap();
    assert!(
        owner
            .borrow_mut()
            .begin_source_close_fixture(end, end + Duration::from_secs(2))
            .is_err(),
        "close cannot begin before the latest observed owner clock"
    );
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    assert!(!owner.borrow().worker_snapshot_fixture().operation_pending);
    drop(guard);
}

#[test]
fn expired_original_source_close_deadline_cannot_be_replaced_by_later_begin() {
    let (_folder, owner, guard, now) = terminal_owner();
    let original_deadline = now - Duration::from_nanos(1);
    assert!(owner
        .borrow_mut()
        .begin_source_close_fixture(now, original_deadline)
        .is_err());
    assert_eq!(
        owner.borrow().outcome_fixture(),
        "unknown",
        "expired original bound must fence the owner"
    );
    assert!(
        owner
            .borrow_mut()
            .begin_source_close_fixture(now, now + Duration::from_secs(2))
            .is_err(),
        "a later deadline cannot renew the original bound"
    );
    assert!(!owner.borrow().worker_snapshot_fixture().operation_pending);
    drop(guard);
}

fn terminal_owner_for_shell_poll() -> (
    std::path::PathBuf,
    Rc<RefCell<MeasurementRunOwner>>,
    OwnerGuard,
    Instant,
) {
    let (folder, profile) = standalone_profile_fixture();
    let p = plan("diagnostic30s-code-active120");
    let mut b = binding(&p);
    b.source_pid = 39092;
    b.plan_file_sha256 = "cfaa5d93ca880b1cc6b80ada068fc24abcf1840def91cb9c5b51f62562d0932c".into();
    let transport = MeasurementTransport::synthetic(profile.clone(), p.clone(), b).unwrap();
    let ledger = MeasurementLedger::new(
        p,
        PhaseOwner {
            id: "synthetic-app".into(),
            generation: "synthetic-app-generation".into(),
            phase_id: "synthetic-phase".into(),
        },
        0,
    )
    .unwrap();
    let origin = Instant::now() - Duration::from_secs(31);
    let owner = Rc::new(RefCell::new(MeasurementRunOwner::new_fixture(
        profile, transport, ledger, origin,
    )));
    let guard = OwnerGuard(owner.clone());
    let limit = Duration::from_secs(2);
    captured_source_file(&folder, "armed", POST_ARMED);
    owner
        .borrow_mut()
        .read_slot_fixture(Slot::Armed, origin, origin + limit)
        .unwrap();
    owner
        .borrow_mut()
        .publish_captured_ready_fixture(POST_READY.as_bytes(), origin, origin + limit)
        .unwrap();
    captured_source_file(&folder, "active", POST_ACTIVE);
    owner
        .borrow_mut()
        .read_slot_fixture(Slot::Active, origin, origin + limit)
        .unwrap();
    owner
        .borrow_mut()
        .captured_started_fixture(POST_STARTED.as_bytes(), origin, origin + limit)
        .unwrap();
    for (name, slot, raw) in [
        ("checkpoint-00", Slot::Checkpoint(0), POST_CHECK0),
        ("checkpoint-01", Slot::Checkpoint(1), POST_CHECK1),
    ] {
        captured_source_file(&folder, name, raw);
        owner
            .borrow_mut()
            .read_slot_fixture(slot, origin, origin + limit)
            .unwrap();
    }
    let end = origin + Duration::from_secs(30);
    owner
        .borrow_mut()
        .captured_ended_fixture(POST_ENDED.as_bytes(), end, end + limit)
        .unwrap();
    for (name, slot, raw) in [
        ("checkpoint-02", Slot::Checkpoint(2), POST_CHECK2),
        ("guard", Slot::Guard, POST_GUARD),
        ("terminal", Slot::Terminal, POST_TERMINAL),
    ] {
        captured_source_file(&folder, name, raw);
        owner
            .borrow_mut()
            .read_slot_fixture(slot, end, end + limit)
            .unwrap();
    }
    owner.borrow_mut().sync_source_fixture().unwrap();
    assert_eq!(
        owner.borrow().source_terminal_fixture().as_deref(),
        Some(hash(POST_TERMINAL.as_bytes()).as_str())
    );
    (folder, owner, guard, end)
}

#[gpui_kit::test]
fn shell_poll_drives_captured_source_close_and_root_join_under_one_synthetic_bound(
    cx: &mut TestAppContext,
) {
    let (folder, owner, guard, _terminal_time) = terminal_owner_for_shell_poll();
    captured_source_file(&folder, "source-closed", POST_CLOSED);
    with_shell_measurement_route_fixture(cx, move |shell, window, cx, _, _, _, _, _| {
        shell.route("code", window, cx).unwrap();
        let root = Rc::new(RefCell::new(crate::MeasurementRootFixture::default()));
        root.borrow_mut().retain(owner.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2); // synthetic fixture bound only
        root.borrow_mut()
            .seed_source_close_deadline_fixture(deadline)
            .expect("root retains its original fixture deadline");
        assert_eq!(
            root.borrow().source_close_deadline_fixture(),
            Some(deadline)
        );
        shell.bindings.measurement_root = Some(root.clone());
        shell
            .measurement_attach_owner_fixture(owner.clone())
            .unwrap();
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release = ReleaseOnDrop(Some(release_tx));
        owner.borrow_mut().gate_next_fixture(entered_tx, release_rx);
        shell.begin_close(window, cx);
        assert!(shell.closing.is_some());
        shell.poll_close(window, cx);
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("actual SourceClosed fixed-slot read must enter gate");
        for _ in 0..4 {
            shell.poll_close(window, cx);
            assert!(owner.borrow().worker_snapshot_fixture().operation_pending);
            assert_eq!(owner.borrow().pending_deadline_fixture(), Some(deadline));
            assert_eq!(
                root.borrow().source_close_deadline_fixture(),
                Some(deadline)
            );
            assert!(!root.borrow().joined);
        }
        drop(release);
        let wall = Instant::now() + Duration::from_secs(2);
        while !root.borrow().joined {
            shell.poll_close(window, cx);
            assert!(
                Instant::now() < wall,
                "shell must drive actual source read and worker join"
            );
            std::thread::yield_now();
        }
        assert_eq!(
            owner.borrow().source_closed_fixture().as_deref(),
            Some(hash(POST_CLOSED.as_bytes()).as_str())
        );
        assert!(!owner.borrow().worker_snapshot_fixture().retains_worker);
        assert!(
            owner.borrow().overall_pending_fixture(),
            "source close and worker join are not global acceptance"
        );
        drop(guard);
    });
}

#[gpui_kit::test]
fn shell_poll_without_root_bound_retains_source_worker_and_does_not_read(cx: &mut TestAppContext) {
    let (folder, owner, guard, _terminal_time) = terminal_owner_for_shell_poll();
    captured_source_file(&folder, "source-closed", POST_CLOSED);
    with_shell_measurement_route_fixture(cx, move |shell, window, cx, _, _, _, _, _| {
        shell.route("code", window, cx).unwrap();
        let root = Rc::new(RefCell::new(crate::MeasurementRootFixture::default()));
        root.borrow_mut().retain(owner.clone()).unwrap();
        assert!(root.borrow().source_close_deadline_fixture().is_none());
        shell.bindings.measurement_root = Some(root.clone());
        shell
            .measurement_attach_owner_fixture(owner.clone())
            .unwrap();
        shell.begin_close(window, cx);
        assert!(shell.closing.is_some());
        for _ in 0..4 {
            shell.poll_close(window, cx);
            assert!(owner.borrow().source_closed_fixture().is_none());
            assert!(!owner.borrow().worker_snapshot_fixture().operation_pending);
            assert!(owner.borrow().worker_snapshot_fixture().retains_worker);
            assert!(!root.borrow().joined);
            assert!(!shell.disposed);
        }
        drop(guard);
    });
}

fn assert_unknown_terminal_worker_is_joined_for_containment(
    owner: &Rc<RefCell<MeasurementRunOwner>>,
    now: Instant,
) {
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    assert_eq!(
        owner.borrow().worker_snapshot_fixture().state,
        crate::continuation_measurement_transport::State::Terminal
    );
    let _ = owner.borrow_mut().retire_after_source_drain(now);
    assert_ne!(
        owner.borrow().worker_snapshot_fixture().state,
        crate::continuation_measurement_transport::State::Terminal,
        "Unknown must stop the idle terminal worker for containment"
    );
    let wall = Instant::now() + Duration::from_secs(2);
    loop {
        let result = owner.borrow_mut().retire_after_source_drain(now);
        match result {
            Ok(false) => {}
            Err(_) if !owner.borrow().worker_snapshot_fixture().retains_worker => break,
            Ok(true) => panic!("Unknown cannot become clean success"),
            Err(_) => {}
        }
        assert!(
            Instant::now() < wall,
            "actual worker must join for containment"
        );
        std::thread::yield_now();
    }
    assert_eq!(owner.borrow().outcome_fixture(), "unknown");
    assert!(!owner.borrow().worker_snapshot_fixture().retains_worker);
    assert!(
        !owner.borrow().worker_join_failed_fixture(),
        "actual worker join must have succeeded"
    );
}

#[test]
fn expired_source_close_begin_stops_and_joins_terminal_worker_without_clean_success() {
    let (_folder, owner, guard, now) = terminal_owner();
    assert!(owner
        .borrow_mut()
        .begin_source_close_fixture(now, now - Duration::from_nanos(1))
        .is_err());
    assert_unknown_terminal_worker_is_joined_for_containment(&owner, now);
    drop(guard);
}

#[test]
fn idle_source_close_clock_rollback_stops_and_joins_without_clean_success() {
    let (_folder, owner, guard, now) = terminal_owner();
    let later = now + Duration::from_millis(1);
    owner
        .borrow_mut()
        .begin_source_close_fixture(now, now + Duration::from_secs(2))
        .unwrap();
    owner.borrow_mut().poll_source_close_fixture(later).unwrap();
    let wall = Instant::now() + Duration::from_secs(2);
    while owner.borrow().worker_snapshot_fixture().operation_pending {
        owner.borrow_mut().poll_source_close_fixture(later).unwrap();
        assert!(Instant::now() < wall);
        std::thread::yield_now();
    }
    assert!(owner.borrow_mut().poll_source_close_fixture(now).is_err());
    assert_unknown_terminal_worker_is_joined_for_containment(&owner, later);
    drop(guard);
}

mod post_gpui_bundle {
    use super::*;
    include!("post_gpui_bundle.rs");
}
