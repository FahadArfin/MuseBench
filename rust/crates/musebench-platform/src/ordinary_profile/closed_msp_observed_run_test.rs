#[test]
fn restored_owned_native_run_reopens_in_original_history_after_completion_cancellation_and_lost_pipe(
) {
    use super::super::closed_code_composer::{OrdinaryMspReview, OrdinarySavedNavigation as Nav};
    use crate::process::{
        with_inert_interactive_guarded, InteractiveMspEvent, InteractiveResumedUpdate,
    };
    use std::time::{Duration, Instant};
    let until = || Instant::now() + Duration::from_secs(10);
    for (mode, outcome, owned) in [
        ("restored-observe-complete", "completed", true),
        ("restored-observe-cancel", "cancelled", true),
        ("restored-observe-lost", "unknown", true),
        ("restored-observe-complete", "unowned", false),
    ] {
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create(outcome).unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let js = |script: &str, action: &str, ids: &[&str]| {
            let r = std::process::Command::new("node")
                .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .arg(format!("test/fixtures/{script}.mjs"))
                .args([action, &data, &projects])
                .args(ids)
                .output()
                .unwrap();
            assert!(
                r.status.success(),
                "{script} {action}: {}",
                String::from_utf8_lossy(&r.stderr)
            );
            serde_json::from_slice::<serde_json::Value>(&r.stdout).unwrap()
        };
        let starter = js("native-cold-navigation", "seed", &[]);
        let project = starter["projects"][1].as_str().unwrap();
        let task = Nav::create_disconnected_muse(
            profile.clone(),
            project,
            starter["chats"][3].as_str(),
            "Restored work",
            until(),
        )
        .unwrap();
        let oracle = |phase: &str| js("native-cold-msp-observed-run", phase, &[&task]);
        oracle(if owned { "seed" } else { "seed-unowned" });
        let admission = OrdinaryMspReview::load(profile.clone(), project, &task, until())
            .unwrap()
            .prepare(until())
            .unwrap();
        admission.claim_opening().unwrap();
        let open = admission.opening_fence();
        let confirmed = admission.confirmed_fence();
        let cmd = admission.command_id().to_owned();
        with_inert_interactive_guarded(
            project,
            &task,
            mode,
            &cmd,
            move |starting, session, deadline| {
                session == Some("owned-parent")
                    && if starting {
                        open(deadline).is_ok()
                    } else {
                        confirmed("owned-parent", deadline)
                    }
            },
            |peer| {
                let mut source = admission.confirm(peer.opened(), until()).unwrap();
                assert_eq!(source.owned_active_turn_id(), owned.then_some("owned-turn"));
                let wait = |phase:&str,wanted: fn(&InteractiveResumedUpdate) -> bool| {
                    let end = until();
                    loop {
                        assert!(
                            Instant::now() < end,
                            "Missing owned {mode} {phase} update; peer status {:?}",
                            peer.terminal()
                        );
                        if let Some(InteractiveMspEvent::ResumedTurn(e)) = peer.try_event() {
                            if wanted(&e) {
                                return e;
                            }
                        }
                        std::thread::sleep(Duration::from_millis(3));
                    }
                };
                let original = wait("initial",|e| e.status() == "running");
                assert_eq!(original.root_turn_id(), "owned-turn");
                assert_eq!(
                    source
                        .observe_resumed_turn(peer, &original, until())
                        .unwrap(),
                    owned
                );
                peer.models(until()).unwrap();
                let delta = wait("partial",|e| {
                    e.assistant_items()
                        .iter()
                        .any(|(id, s)| id == "resumed-answer" && s == "Resumed Ω continues")
                });
                assert_eq!(
                    source.observe_resumed_turn(peer, &delta, until()).unwrap(),
                    owned
                );
                assert!(!source
                    .observe_resumed_turn(peer, &original, until())
                    .unwrap());
                if owned {
                    oracle("running");
                }
                let _ = peer.models(until());
                let done = wait("terminal",|e| e.status() != "running");
                assert_eq!(done.status(), if owned { outcome } else { "completed" });
                if outcome == "cancelled" {
                    assert_eq!(done.reason(), Some("User requested cancellation."));
                }
                assert_eq!(
                    source.observe_resumed_turn(peer, &done, until()).unwrap(),
                    owned
                );
                assert!(!source.observe_resumed_turn(peer, &delta, until()).unwrap());
            },
        );
        oracle(outcome);
    }
}

#[test]
fn restored_turn_persistence_failure_fences_replay_and_preserves_running_receipt(
) {
    use super::super::closed_code_composer::{OrdinaryMspReview, OrdinarySavedNavigation as Nav};
    use crate::process::{
        with_inert_interactive_guarded, InteractiveMspEvent, InteractiveResumedUpdate,
    };
    use std::time::{Duration, Instant};
    let until = || Instant::now() + Duration::from_secs(10);
    for (mode, outcome, owned) in [
        ("restored-observe-complete", "completed", true),
    ] {
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create(outcome).unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let js = |script: &str, action: &str, ids: &[&str]| {
            let r = std::process::Command::new("node")
                .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .arg(format!("test/fixtures/{script}.mjs"))
                .args([action, &data, &projects])
                .args(ids)
                .output()
                .unwrap();
            assert!(
                r.status.success(),
                "{script} {action}: {}",
                String::from_utf8_lossy(&r.stderr)
            );
            serde_json::from_slice::<serde_json::Value>(&r.stdout).unwrap()
        };
        let starter = js("native-cold-navigation", "seed", &[]);
        let project = starter["projects"][1].as_str().unwrap();
        let task = Nav::create_disconnected_muse(
            profile.clone(),
            project,
            starter["chats"][3].as_str(),
            "Restored work",
            until(),
        )
        .unwrap();
        let oracle = |phase: &str| js("native-cold-msp-observed-run", phase, &[&task]);
        oracle(if owned { "seed" } else { "seed-unowned" });
        let admission = OrdinaryMspReview::load(profile.clone(), project, &task, until())
            .unwrap()
            .prepare(until())
            .unwrap();
        admission.claim_opening().unwrap();
        let open = admission.opening_fence();
        let confirmed = admission.confirmed_fence();
        let cmd = admission.command_id().to_owned();
        with_inert_interactive_guarded(
            project,
            &task,
            mode,
            &cmd,
            move |starting, session, deadline| {
                session == Some("owned-parent")
                    && if starting {
                        open(deadline).is_ok()
                    } else {
                        confirmed("owned-parent", deadline)
                    }
            },
            |peer| {
                let mut source = admission.confirm(peer.opened(), until()).unwrap();
                assert_eq!(source.owned_active_turn_id(), owned.then_some("owned-turn"));
                let wait = |phase:&str,wanted: fn(&InteractiveResumedUpdate) -> bool| {
                    let end = until();
                    loop {
                        assert!(
                            Instant::now() < end,
                            "Missing owned {mode} {phase} update; peer status {:?}",
                            peer.terminal()
                        );
                        if let Some(InteractiveMspEvent::ResumedTurn(e)) = peer.try_event() {
                            if wanted(&e) {
                                return e;
                            }
                        }
                        std::thread::sleep(Duration::from_millis(3));
                    }
                };
                let original = wait("initial",|e| e.status() == "running");
                assert_eq!(original.root_turn_id(), "owned-turn");
                assert_eq!(
                    source
                        .observe_resumed_turn(peer, &original, until())
                        .unwrap(),
                    owned
                );
                peer.models(until()).unwrap();
                let delta = wait("partial",|e| {
                    e.assistant_items()
                        .iter()
                        .any(|(id, s)| id == "resumed-answer" && s == "Resumed Ω continues")
                });
                assert_eq!(
                    source.observe_resumed_turn(peer, &delta, until()).unwrap(),
                    owned
                );
                assert!(!source
                    .observe_resumed_turn(peer, &original, until())
                    .unwrap());
                let _ = peer.models(until());
                let done = wait("terminal",|e| e.status() != "running");
                assert_eq!(done.status(), if owned { outcome } else { "completed" });
                if outcome == "cancelled" {
                    assert_eq!(done.reason(), Some("User requested cancellation."));
                }
                let unknown = super::super::closed_code_composer::ColdComposerError::Unknown;
                let failure = source.observe_resumed_turn_with(peer, &done, until(), || Err(unknown));
                assert_eq!(failure, Err(unknown));
                assert!(source.needs_recovery());
                assert!(!source.observe_resumed_turn(peer, &done, until()).unwrap());
                assert!(source.review_primary_draft(peer, until()).is_err());
            },
        );
        oracle("running");
    }
}
