#[test]
fn saved_project_lessons_reopen_with_original_decisions_and_source_fences() {
    use super::super::closed_code_composer::{
        SavedLessonDecision as Decision, SavedProjectLessons as Lessons,
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = short_git_fixture();
    let profile = Arc::new(fixture.create("db").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let original = |mode: &str| {
        let result = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-lessons.mjs",
                mode,
                &data,
                &projects,
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}: {}",
            mode,
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
    };
    let seed = original("seed");
    let p = seed["projectId"].as_str().unwrap();
    let t = seed["taskId"].as_str().unwrap();
    let m = seed["messageId"].as_str().unwrap();
    let d = || Instant::now() + Duration::from_secs(15);
    let open = || Lessons::inspect(profile.clone(), p, Some(t), d()).unwrap();
    let initial = open();
    let old = initial.lessons()[0]["id"].as_str().unwrap();
    assert!(!initial.promotable(old));
    assert!(initial.lesson_source(old, d()).is_ok());
    initial.decide(old, Decision::Revoke, d()).unwrap();
    assert!(initial.lesson_source(old, d()).is_err());
    let cap = "native-lesson-validation";
    let image = Arc::new(
        crate::windows_services::VerifiedGoalNode::pinned_fixture(
            Path::new("C:/Program Files/nodejs/node.exe"),
            cap,
        )
        .unwrap(),
    );
    let check = super::super::closed_code_composer::SavedProjectChecks::inspect(
        profile.clone(),
        p,
        Some(t),
        d(),
    )
    .unwrap()
    .review_script("proof", image, cap, d())
    .unwrap();
    assert_eq!(
        check
            .run(
                &std::sync::atomic::AtomicBool::new(false),
                Duration::from_secs(8)
            )
            .unwrap()
            .status,
        "passed"
    );
    let proposal = open();
    assert!(proposal.message("absent", d()).is_err());
    let message = proposal.message(m, d()).unwrap();
    let path = Path::new(seed["root"].as_str().unwrap()).join("guide.md");
    std::fs::write(&path, "changed since review").unwrap();
    assert!(proposal
        .propose(&message, "stale", "stale", "stale", d())
        .is_err());
    std::fs::write(path, "original project file").unwrap();
    let first = proposal
        .propose(
            &message,
            "  Retention 🧭 ",
            " Keep files 🧭. ",
            " Project ",
            d(),
        )
        .unwrap();
    let fresh = open();
    let message = fresh.message(m, d()).unwrap();
    assert!(fresh
        .propose(&message, "Duplicate", "Keep files 🧭.", "Project", d())
        .is_err());
    assert!(!fresh.promotable(&first));
    fresh.decide(&first, Decision::Accept, d()).unwrap();
    let second = open();
    assert!(second.promotable(&first));
    let message = second.message(m, d()).unwrap();
    assert_eq!(second.lesson_source(&first, d()).unwrap(), (message.role().to_owned(), message.text().to_owned()));
    let other = second
        .propose(&message, "Follow up", "Independent change.", "Review", d())
        .unwrap();
    original("accepted");
    assert!(open().decide(&other, Decision::Accept, d()).is_err());
    open().decide(&other, Decision::Reject, d()).unwrap();
    open().decide(&first, Decision::Revoke, d()).unwrap();
    assert!(!open().promotable(&first));
    assert_eq!(original("final")["count"], 3);
}
