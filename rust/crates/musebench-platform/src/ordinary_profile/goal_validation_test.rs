#[test]
fn original_direct_goal_validation_runs_and_fences_changes() {
    use crate::process::{GoalCheckStatus, GoalValidationReview};
    use crate::windows_services::VerifiedGoalNode;
    use std::{
        process::Command,
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("goal-direct-validation").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let seed = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-goal-validation.mjs", &data, &projects])
        .output()
        .unwrap();
    assert!(
        seed.status.success(),
        "{}",
        String::from_utf8_lossy(&seed.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&seed.stdout).unwrap();
    let project = value["project"].as_str().unwrap();
    let task = value["task"].as_str().unwrap();
    let image = Arc::new(
        VerifiedGoalNode::pinned_fixture(Path::new("C:/Program Files/nodejs/node.exe"), "fixture")
            .unwrap(),
    );
    let names = ["pass".to_owned(), "fail".to_owned(), "wait".to_owned()];
    let deadline = || Instant::now() + Duration::from_secs(12);
    let review =
        GoalValidationReview::capture(profile, project, task, image, "fixture", &names, deadline())
            .unwrap();
    assert_eq!(
        review.declaration()["scripts"][0]["argv"],
        serde_json::json!(["pass.mjs"])
    );
    let stop = AtomicBool::new(false);
    let pass = review.run_script(0, &stop, deadline()).unwrap();
    assert_eq!(pass.status, GoalCheckStatus::Passed);
    assert_eq!(pass.exit_code, Some(0));
    assert!(pass.cleanup_confirmed);
    assert!(pass.log.contains("synthetic pass"));
    let failed = review.run_script(1, &stop, deadline()).unwrap();
    assert_eq!(failed.status, GoalCheckStatus::Failed);
    assert_eq!(failed.exit_code, Some(7));
    assert!(failed.cleanup_confirmed);
    assert!(failed.log.contains("synthetic failure"));
    let script_path = Path::new(value["root"].as_str().unwrap()).join("pass.mjs");
    std::fs::write(&script_path, "console.log('changed');\n").unwrap();
    assert!(review.verify(deadline()).is_err());
    assert!(review.run_script(0, &stop, deadline()).is_err());
    std::fs::write(&script_path, "console.log('synthetic pass');\n").unwrap();
    review.verify(deadline()).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let signal = cancel.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(250));
        signal.store(true, Ordering::Release);
    });
    let stopped = review.run_script(2, &cancel, deadline()).unwrap();
    thread.join().unwrap();
    assert_eq!(stopped.status, GoalCheckStatus::Stopped);
    assert!(stopped.cleanup_confirmed);
    assert!(review.verify(deadline()).is_err());
    assert!(review.run_script(0, &stop, deadline()).is_err());
}
