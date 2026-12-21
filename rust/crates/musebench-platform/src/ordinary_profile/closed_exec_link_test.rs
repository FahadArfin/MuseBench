#[test]
fn saved_exec_link_recovery_changes_only_the_reviewed_original_session() {
    use super::super::closed_code_composer::{
        ExecLinkRecovery, OrdinaryMspReview, OrdinarySavedNavigation as Nav, SavedExecLinkReview,
    };
    use std::{process::Command, time::{Duration, Instant}};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("saved-exec-link").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(8);
    let run = |file: &str, action: &str, args: &[&str]| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{file}.mjs")).args([action, &data, &projects])
            .args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        out.stdout
    };
    let ids: serde_json::Value = serde_json::from_slice(&run("native-cold-navigation","seed",&[])).unwrap();
    let p = ids["projects"][1].as_str().unwrap();
    let task = Nav::create_disconnected_muse(profile.clone(), p, ids["chats"][3].as_str(),
        "Review a saved connection", until()).unwrap();
    let original = |op: &str| run("native-cold-exec-link", op, &[&task]);
    let retained = || serde_json::from_slice::<serde_json::Value>(&original("snapshot")).unwrap();
    let review = || SavedExecLinkReview::load(profile.clone(), p, &task, until());
    assert!(review().is_err());
    original("seed-full");
    assert!(review().is_err());
    original("seed-unseeded");
    let unseeded = review().unwrap();
    assert!(!unseeded.can_continue());
    assert!(unseeded.recover(ExecLinkRecovery::Continue, until()).is_err());
    let stale = review().unwrap();
    original("seed-legacy");
    assert!(stale.recover(ExecLinkRecovery::Fresh, until()).is_err());
    for variant in ["seed-legacy", "seed-restricted"] {
        original(variant);
        assert!(OrdinaryMspReview::load(profile.clone(), p, &task, until()).is_err());
        let before = retained();
        let link = review().unwrap();
        assert!(link.can_continue());
        link.recover(ExecLinkRecovery::Continue, until()).unwrap();
        assert_eq!(before, retained());
        original("verify-ready");
        assert!(!review().unwrap().can_continue());
        let before = retained();
        review().unwrap().recover(ExecLinkRecovery::Fresh, until()).unwrap();
        assert_eq!(before, retained());
        original("verify-fresh");
        assert!(review().is_err());
    }
}
