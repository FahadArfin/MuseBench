#[test]
fn saved_goal_pauses_and_edits_the_original_driver_without_starting_it() {
    use super::super::closed_code_composer::{
        ColdComposerError as E, OrdinarySavedNavigation as Nav, SavedGoalChange as Change,
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-goal").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(7);
    let run = |helper: &str, action: &str, args: &[&str]| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                format!("test/fixtures/{helper}.mjs"),
                action.to_owned(),
                data.clone(),
                projects.clone(),
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let ids: serde_json::Value =
        serde_json::from_slice(&run("native-cold-navigation", "seed", &[])).unwrap();
    let p = ids["projects"][1].as_str().unwrap();
    let t = Nav::create_disconnected_muse(
        profile.clone(),
        p,
        ids["chats"][3].as_str(),
        "Goal review",
        until(),
    )
    .unwrap();
    let baseline: serde_json::Value =
        serde_json::from_slice(&run("native-cold-goal", "original", &[&t])).unwrap();
    let open = || Nav::review_goal(profile.clone(), p, &t, until()).unwrap();
    let change = |goal, action| Nav::change_goal(profile.clone(), goal, action, until());
    let initial = open();
    assert_eq!(initial.objective.as_deref(), Some("Original intent"));
    assert!(initial.continuation_armed);
    change(initial.clone(), Change::PauseContinuation).unwrap();
    assert_eq!(change(initial, Change::PauseContinuation), Err(E::Stale));
    let paused = open();
    assert!(!paused.continuation_armed);
    assert!(!paused.paused);
    assert_eq!(
        change(
            paused.clone(),
            Change::Set {
                objective: "😀".repeat(501),
                paused: true
            }
        ),
        Err(E::Unsupported)
    );
    change(
        paused,
        Change::Set {
            objective: "\u{feff}Review the saved work Ω. ".into(),
            paused: true,
        },
    )
    .unwrap();
    let after = open();
    assert!(after.paused);
    assert!(!after.continuation_armed);
    assert_eq!(after.objective.as_deref(), Some("Review the saved work Ω."));
    let verify = rusqlite::Connection::open(Path::new(&data).join("musebench.sqlite")).unwrap();
    let raw: String = verify
        .query_row("SELECT json FROM tasks WHERE id=?1", [&t], |r| r.get(0))
        .unwrap();
    let row: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(row["updatedAt"].as_str().unwrap() > baseline["updatedAt"].as_str().unwrap());
    let mut expected = baseline["goal"].clone();
    expected["objective"] = "Review the saved work Ω.".into();
    expected["status"] = "paused".into();
    expected["driver"]["armed"] = false.into();
    expected["driver"]["reason"] = "Goal edited".into();
    assert_eq!(row["goal"], expected);
    drop(verify);
    run("native-cold-goal", "verify", &[&t]);
}
