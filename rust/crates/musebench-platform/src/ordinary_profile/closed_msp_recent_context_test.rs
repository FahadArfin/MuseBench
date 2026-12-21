#[test]
fn recent_context_owned_session_and_offline_clear_reopen_in_original() {
    use super::super::closed_code_composer::{msp_session, OrdinarySavedNavigation as Nav, SavedOfflineRecentContext, SavedRecentContextChange};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("recent-context").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let run = |file: &str, op: &str, ids: &[&str]| {
        let out = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{file}.mjs")).args([op, &data, &projects]).args(ids).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        out.stdout
    };
    let ids: serde_json::Value = serde_json::from_slice(&run("native-cold-navigation", "seed", &[])).unwrap();
    let project = ids["projects"][1].as_str().unwrap();
    let deadline = || std::time::Instant::now() + std::time::Duration::from_secs(8);
    let task = Nav::create_disconnected_muse(profile.clone(), project, ids["chats"][3].as_str(), "Recent context", deadline()).unwrap();
    run("native-cold-msp-pending", "seed-owned", &[&task]);
    run("native-cold-msp-compaction", "seed", &[&task]);
    msp_session::recent_fixture(profile.clone(), project, &task);
    run("native-cold-recent-context", "staged", &[&task]);
    let mut review = SavedOfflineRecentContext::open(profile.clone(), project, &task, deadline()).unwrap();
    assert!(review.staged() && review.auto_prepare());
    review.clear(true, true, deadline()).unwrap();
    drop(review);
    run("native-cold-recent-context", "cleared", &[&task]);
    let mut review = SavedOfflineRecentContext::open(profile, project, &task, deadline()).unwrap();
    review.change(SavedRecentContextChange::Prepare(4), deadline()).unwrap();
    assert!(review.section().is_some());
    review.change(SavedRecentContextChange::Stage, deadline()).unwrap();
    drop(review);
    run("native-cold-recent-context", "restaged", &[&task]);
}

#[test]
fn recent_context_moves_with_exact_draft_to_held_queue_once() {
    use super::super::closed_code_composer::{msp_session, OrdinarySavedNavigation as Nav};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("recent-queue").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let run = |file: &str, op: &str, ids: &[&str]| {
        let out = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{file}.mjs")).args([op, &data, &projects]).args(ids).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr)); out.stdout
    };
    let ids: serde_json::Value = serde_json::from_slice(&run("native-cold-navigation", "seed", &[])).unwrap();
    let project = ids["projects"][1].as_str().unwrap();
    let deadline = || std::time::Instant::now() + std::time::Duration::from_secs(8);
    let task = Nav::create_disconnected_muse(profile.clone(), project, ids["chats"][3].as_str(), "Queue recent context", deadline()).unwrap();
    run("native-cold-exec-turn", "seed", &[&task]);
    run("native-cold-msp-pending", "seed-owned", &[&task]);
    run("native-cold-msp-compaction", "seed", &[&task]);
    msp_session::recent_queue_fixture(profile, project, &task);
    run("native-cold-recent-context", "queued", &[&task]);
}
