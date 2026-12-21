#[test]
fn saved_schedules_original_reopens_paused_removed_and_interrupted_runs() {
    use crate::ordinary_profile::{OrdinarySavedSchedules, SavedScheduleChange};
    use std::{
        path::Path,
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("saved-schedules").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let run = |action: &str| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-saved-schedules.mjs",
                action,
                &data,
                &projects,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let seed = run("seed");
    let deadline = || Instant::now() + Duration::from_secs(5);
    let open = || {
        OrdinarySavedSchedules::open(
            profile.clone(),
            seed["project"].as_str().unwrap(),
            seed["task"].as_str(),
            deadline(),
        )
        .unwrap()
    };
    let review = open();
    assert_eq!(review.withheld, 1);
    let names: Vec<_> = review.rows().iter().map(|r| r.title.as_str()).collect();
    assert_eq!(names, ["Historical", "Interrupted", "Overdue"]);
    assert_eq!(review.rows()[0].recent[0].0, "completed");
    assert!(review.rows()[1].interrupted);
    assert!(review.rows()[2].enabled);
    assert_eq!(
        review.rows()[2].next_at.as_deref(),
        Some("2020-01-01T01:00:00.000Z")
    );
    review
        .change(2, SavedScheduleChange::Pause, deadline())
        .unwrap();
    assert!(
        review
            .change(0, SavedScheduleChange::Remove, deadline())
            .is_err()
    );
    let second = open();
    assert!(!second.rows()[2].enabled);
    assert!(
        second
            .change(1, SavedScheduleChange::Remove, deadline())
            .is_err()
    );
    second
        .change(1, SavedScheduleChange::ReviewInterruption, deadline())
        .unwrap();
    let third = open();
    assert_eq!(third.rows()[1].recent[0].0, "uncertain");
    third
        .change(0, SavedScheduleChange::Remove, deadline())
        .unwrap();
    assert_eq!(run("verify"), true);
}
