#[test]
fn reviewed_goal_runs_selected_chat_and_direct_validation_then_reopens_original_state() {
    use super::super::closed_code_composer::OrdinarySavedNavigation as Nav;
    use crate::process::{SavedGoalContinuation, SavedRestrictedConnection};
    use crate::windows_services::{VerifiedGoalNode, VerifiedMuseExecutable};
    use serde_json::Value;
    use std::{
        process::Command,
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("reviewed-goal-sequence").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(20);
    let run = |helper: &str, action: &str, args: &[&str]| {
        let o = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{helper}.mjs"))
            .args([action, &data, &projects])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice::<Value>(&o.stdout).unwrap()
    };
    let ids = run("native-cold-navigation", "seed", &[]);
    let p = ids["projects"][1].as_str().unwrap();
    let task = Nav::create_disconnected_muse(
        profile.clone(),
        p,
        ids["chats"][3].as_str(),
        "Explicit bounded continuation",
        until(),
    )
    .unwrap();
    run("native-cold-goal-continue", "seed", &[&task]);
    VerifiedMuseExecutable::with_inert_saved_turn(|muse, sel| {
        let connection = Arc::new(
            SavedRestrictedConnection::connect(profile.clone(), p, &task, muse, sel, until())
                .unwrap(),
        );
        let node = Arc::new(
            VerifiedGoalNode::pinned_fixture(
                Path::new("C:/Program Files/nodejs/node.exe"),
                "goal-node",
            )
            .unwrap(),
        );
        let review = || {
            SavedGoalContinuation::review(
                profile.clone(),
                p,
                &task,
                connection.clone(),
                node.clone(),
                "goal-node",
                2,
                1,
                until(),
            )
            .unwrap()
        };
        let reviewed = review();
        let mut notices = Vec::new();
        let result = reviewed
            .original_public_fixture(&AtomicBool::new(false), |n| notices.push(n))
            .unwrap_or_else(|e| panic!("goal {e:?}; {notices:?}"));
        assert_eq!(
            result.reason, "Checks passed; review the result",
            "{notices:?}"
        );
        let read = run(
            "native-cold-goal-continue",
            "verify",
            &[
                &task,
                &result.last_prompt_id.unwrap(),
                "Pinned inert answer Ω.",
            ],
        );
        assert_eq!(read["driver"]["id"], result.driver_id);
        assert_eq!(read["driver"]["rounds"], 1);
        let reopened = Nav::review_goal(profile.clone(), p, &task, until())
            .expect("normal goal editor reopens after the run");
        assert!(!reopened.continuation_armed);
        run("native-cold-goal-continue", "fail-check", &[&task]);
        let result = review().run(&AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(result.reason, "Repeated identical validation failure");
        let checks = run(
            "native-cold-goal-continue",
            "verify-paused",
            &[&task, &result.reason],
        );
        assert_eq!(checks["turns"], 3);
        use super::super::closed_code_composer::SavedGoalReview;
        let lost = SavedGoalReview::load(profile.clone(), p, &task, 1, 1, until())
            .unwrap()
            .arm(until())
            .unwrap();
        assert!(SavedGoalReview::load(profile.clone(), p, &task, 1, 1, until()).is_err());
        drop(lost);
        let reopened = Nav::review_goal(profile.clone(), p, &task, until())
            .expect("goal editor recovers without a connected runtime");
        assert!(!reopened.continuation_armed);
        let stopped = run(
            "native-cold-goal-continue",
            "verify-paused",
            &[
                &task,
                "Restarted; explicitly start a new bounded continuation",
            ],
        );
        assert_eq!(stopped["turns"], 3);
    });
}
