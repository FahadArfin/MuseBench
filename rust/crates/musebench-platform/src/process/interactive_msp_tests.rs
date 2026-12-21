use super::*;
#[test]
fn native_billing_retained_account_is_proved_again_before_each_child_dispatch(){
    for mode in ["billing-account-child","billing-stale-child","billing-lost-child"] {assert_billing_child_fixture(mode,None);}
}

const OPEN: &str = "019acc17-57c3-730f-a838-84c9ee44b1d9";
const READ: &str = "019acc17-57c3-730f-a838-84c9ee44b1da";
fn until() -> Instant {
    Instant::now() + Duration::from_secs(7)
}
#[test]
fn restored_queue_releases_only_after_its_own_terminal_on_the_same_peer() {
    with_inert_interactive("p", "t", "restored-queue", OPEN, |handle| {
        assert!(handle.restored_queue_held());
        assert!(handle.refresh_idle_models(until()).is_err());
        assert_eq!(handle.models(until()).unwrap().models.len(), 1);
        let deadline = until();
        while handle.restored_queue()[0].state != musebench_core::msp_handshake::QueueProgress::Running {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(handle.restored_queue_held());
        assert_eq!(handle.models(until()).unwrap().models.len(), 1);
        let deadline = until();
        while handle.restored_queue_held() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(handle.restored_queue()[0].answer.as_deref(), Some("Queue answer"));
        assert_eq!(handle.refresh_idle_models(until()).unwrap().models.len(), 1);
        assert!(handle.close(until()).unwrap().clean_exit);
    });
}

#[test]
fn same_owned_windows_peer_starts_and_resumes_reads_children_and_reports_lost_commands() {
    for mode in ["start", "resume", "lost"] {
        with_inert_interactive("p", "t", mode, OPEN, |handle| {
            let resumed = mode != "start";
            assert_eq!(handle.models(until()).unwrap().models.len(), 1);
            let inventory = serde_json::to_value(handle.inventory(until()).unwrap()).unwrap();
            assert_eq!(inventory["servers"][0]["name"], "musebench_web");
            assert!(!inventory.to_string().contains("secret"));
            if !resumed {
                let deadline = until();
                loop {
                    if let Some(InteractiveMspEvent::Children(rows)) = handle.try_event() {
                        assert_eq!(rows[0].revision, 7);
                        break;
                    }
                    assert!(Instant::now() < deadline, "missing child notice");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            assert!(handle.reviewed_child("parent-item", 6, until()).is_err());
            let target = handle.reviewed_child("parent-item", 7, until()).unwrap();
            assert_eq!(target.target().role, "subagent");
            let child = handle.inspect("parent-item", 7, until()).unwrap();
            assert_eq!(
                child.original_read["history"]["items"][0]["text"],
                "Saved output 🌙"
            );
            assert!(!child.original_read.to_string().contains("private"));
            let receipt = handle.read_result("parent-item", 7, READ, until()).unwrap();
            assert!(receipt.matches_read(&target, READ));
            let expected = if mode == "lost" {
                InteractiveReadStatus::Unconfirmed
            } else {
                InteractiveReadStatus::Accepted
            };
            assert_eq!(receipt.status, expected);
            let mut fake = receipt.clone();
            fake.revision = 8;
            assert!(!fake.matches_read(&target, READ));
            assert!(handle.read_result("parent-item", 7, READ, until()).is_err());
        });
    }
}

#[test]
fn retained_access_rechecks_current_turn_and_human_permission_policy() {
    with_inert_interactive("p", "t", "access-drift", OPEN, |peer| {
        // A fresh read can find work that was absent when the connection opened.
        assert_eq!(peer.confirm_idle_access(until()), Err(ProcessError::Rejected));
        // Busy alone leaves the connection usable. The next read observes idle.
        peer.confirm_idle_access(until()).unwrap();
        // A changed approval authority revokes the connection.
        assert_eq!(peer.confirm_idle_access(until()), Err(ProcessError::Rejected));
        let closed = peer.close(until()).unwrap();
        assert!(closed.cleanup_confirmed && closed.failure.is_some());
    });
}

#[test]
fn stopping_controls_preserve_original_availability_and_separate_command_receipts() {
    use InteractiveChildAction::*;
    with_inert_interactive("p", "t", "controls", OPEN, |peer| {
        let running = peer.reviewed_child("run-item", 7, until()).unwrap();
        let starting = peer.reviewed_child("start-item", 7, until()).unwrap();
        let ready = peer.reviewed_child("parent-item", 7, until()).unwrap();
        assert!(running.target().allows(Interrupt) && running.target().allows(Stop));
        assert!(starting.target().allows(Stop) && !starting.target().allows(Interrupt));
        assert!(ready.target().allows(Close) && !ready.target().allows(Stop));
        assert!(peer
            .control(Close, "run-item", 7, READ, until(), None)
            .is_err());
        for (kind, target, id) in [
            (Interrupt, &running, READ),
            (Stop, &starting, "019acc17-57c3-730f-a838-84c9ee44b1db"),
            (Close, &ready, "019acc17-57c3-730f-a838-84c9ee44b1dc"),
        ] {
            let receipt = peer
                .control(kind, &target.target().item_id, 7, id, until(), None)
                .unwrap();
            assert_eq!(receipt.status, InteractiveReadStatus::Accepted);
            assert!(receipt.matches_control(target, id, kind));
            assert!(!receipt.matches_read(target, id));
            let mut forged = receipt.clone();
            forged.action = ReadResult;
            assert!(!forged.matches_read(target, id));
        }
    });
}
