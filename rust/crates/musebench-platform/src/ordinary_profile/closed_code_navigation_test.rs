#[test]
fn cold_navigation_creates_and_switches_original_projects_and_tasks() {
    use super::super::closed_code_composer::{
        ColdComposerError as E, OrdinarySavedNavigation as Nav,
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-navigation").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let run = |action: &str, args: &[&str]| {
        let report = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-navigation.mjs",
                action,
                &data,
                &projects,
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            report.status.success(),
            "{}",
            String::from_utf8_lossy(&report.stderr)
        );
        report.stdout
    };
    let ids: serde_json::Value = serde_json::from_slice(&run("seed", &[])).unwrap();
    let p1 = ids["projects"][0].as_str().unwrap();
    let p2 = ids["projects"][1].as_str().unwrap();
    let t1 = ids["chats"][0].as_str().unwrap();
    let t2 = ids["chats"][1].as_str().unwrap();
    let t4 = ids["chats"][3].as_str().unwrap();
    let deadline = || Instant::now() + Duration::from_secs(5);
    let select =
        |old, chat, p, t| Nav::select(profile.clone(), Some(old), Some(chat), p, t, deadline());
    assert_eq!(select(p2, t4, p1, None).unwrap().as_deref(), Some(t2));
    assert_eq!(select(p2, t4, p1, Some(t1)), Err(E::Stale));
    assert_eq!(select(p1, t2, p1, Some(t1)).unwrap().as_deref(), Some(t1));
    let id = Nav::create_manual(
        profile.clone(),
        p1,
        Some(t1),
        "Another manual chat",
        deadline(),
    )
    .unwrap();
    run("changed", &[]);
    assert!(matches!(select(p1, &id, p1, Some(t1)), Err(E::Unsupported)));
    let created = Nav::create_project(
        profile.clone(),
        Some(p1),
        Some(&id),
        "Project 月",
        "Build this.",
        "Use fixtures.",
        deadline(),
    )
    .unwrap();
    let new = Nav::create_manual(
        profile.clone(),
        &created,
        None,
        "Native chat 月",
        deadline(),
    )
    .unwrap();
    let muse = Nav::create_disconnected_muse(
        profile.clone(),
        &created,
        Some(&new),
        "Offline Muse",
        deadline(),
    )
    .unwrap();
    let root = roots.saved_probe_root(&created, &muse, deadline()).unwrap().unwrap();
    assert!(roots.model_workspace(&root).is_ok());
    assert!(roots.saved_probe_root(p1, &muse, deadline()).unwrap().is_none());
    assert!(roots.saved_probe_root(&created, &new, deadline()).unwrap().is_none());
    assert_eq!(
        select(&created, &muse, &created, Some(&new))
            .unwrap()
            .as_deref(),
        Some(new.as_str())
    );
    assert!(roots.saved_probe_root(&created, &muse, deadline()).unwrap().is_none());
    assert!(roots.saved_probe_root(&created, &new, deadline()).unwrap().is_none());
    run("verify", &[&created, &new, t1, &muse]);

    use super::super::closed_code_composer::{OrdinarySavedComposer, SavedChatChange as Change};
    let mut composer =
        OrdinarySavedComposer::open(profile.clone(), &created, &new, deadline()).unwrap();
    composer
        .save_text("Needle-Σ project journal", "chat", deadline())
        .unwrap();
    composer.append_journal(deadline()).unwrap();
    drop(composer);
    let search = |q: &str, archived| {
        roots
            .search_bootstrap_project_chats(q, archived, deadline())
            .unwrap()
            .unwrap()
    };
    let query = search("needle-σ", false);
    assert_eq!(query["total"], 1);
    assert_eq!(query["items"][0]["id"], new);
    assert_eq!(query["items"][0]["snippet"], "Needle-Σ project journal");
    let hit = query["items"][0]["messageId"].as_str().unwrap();
    assert_eq!(
        roots
            .read_bootstrap_history_page(&new, Some(hit), true, deadline())
            .unwrap()
            .unwrap()["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["id"],
        hit
    );
    let edit = |id: &str, stamp: &str, change| {
        Nav::edit_chat(
            profile.clone(),
            Some(&created),
            Some(&new),
            &created,
            id,
            stamp,
            change,
            deadline(),
        )
    };
    let get = |id: &str, archived| {
        search("", archived)["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .cloned()
    };
    let version = |id: &str| {
        get(id, true).unwrap()["updatedAt"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let old = version(&muse);
    edit(&muse, &old, Change::Rename("Renamed 月".into())).unwrap();
    assert_eq!(edit(&muse, &old, Change::Pin(true)), Err(E::Stale));
    edit(&muse, &version(&muse), Change::Pin(true)).unwrap();
    assert_eq!(search("", false)["items"][0]["id"], muse);
    edit(&muse, &version(&muse), Change::Archive(true)).unwrap();
    assert!(get(&muse, false).is_none());
    let archived = get(&muse, true).unwrap();
    assert_eq!(archived["pinned"], false);
    assert_eq!(archived["archived"], true);
    assert_eq!(
        edit(&muse, &version(&muse), Change::Pin(true)),
        Err(E::Unsupported)
    );
    run("archived", &[&muse, &new]);
    edit(&muse, &version(&muse), Change::Archive(false)).unwrap();
    // Archive the selected chat, confirm its transcript remains accessible,
    // then navigate away from the still-selected archived task.
    edit(&new, &version(&new), Change::Archive(true)).unwrap();
    assert!(roots
        .read_bootstrap_history(&new, None, deadline())
        .unwrap()
        .unwrap()["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["text"] == "Needle-Σ project journal"));
    select(&created, &new, &created, Some(&muse)).unwrap();
    run("roundtrip", &[&muse, &new]);
    assert_eq!(get(&new, true).unwrap()["archived"], false);
    assert_eq!(get(&muse, false).unwrap()["title"], "Original rename");
}

include!("closed_code_reviewer_test.rs");

#[test]
fn native_receipt_recovery() {
    use super::super::closed_code_composer::{msp_session, OrdinarySavedNavigation as Nav};
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-receipt-recovery").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    roots.initialize_new_controller().unwrap();
    let until = || Instant::now() + Duration::from_secs(15);
    let project = Nav::create_project(
        profile.clone(), None, None, "Receipt recovery", "Exercise retained receipts.", "", until(),
    ).unwrap();
    let task = Nav::create_disconnected_muse(profile.clone(), &project, None, "Retained child work", until())
        .unwrap();
    msp_session::native_receipt_recovery_fixture(profile, &project, &task);
}
