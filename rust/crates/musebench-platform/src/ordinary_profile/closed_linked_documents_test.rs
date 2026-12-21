#[test]
fn original_message_links_open_only_reviewed_files_in_the_selected_saved_chat() {
    use crate::ordinary_profile::OrdinaryProjectDocuments as Documents;
    use std::io::Read;
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("linked-documents").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let original = |op: &str, more: &[&str]| {
        let result = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "--no-warnings",
                "test/fixtures/native-message-preview-links.mjs",
                op,
                &data,
                &projects,
            ])
            .args(more)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    let expected: serde_json::Value = serde_json::from_slice(&original("seed", &[])).unwrap();
    let project = expected["project"].as_str().unwrap();
    let task = expected["task"].as_str().unwrap();
    let message = expected["message"].as_str().unwrap();
    let parked = expected["parked"].as_str().unwrap();
    let until = || Instant::now() + Duration::from_secs(8);
    let page = roots
        .read_bootstrap_history_page(task, None, false, until())
        .unwrap()
        .unwrap();
    let row = page["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == message)
        .unwrap();
    let links = row["previewLinks"].as_array().unwrap();
    let paths = expected["expected"].as_array().unwrap();
    assert_eq!(links.len(), paths.len());
    for (i, link) in links.iter().enumerate() {
        assert_eq!(link["index"], i);
        assert_eq!(
            link.as_object().unwrap().len(),
            2,
            "The history projection exposes only title and ordinal."
        );
    }
    assert_eq!(links[0]["title"], "Journal");
    assert_eq!(links[1]["title"], "Ledger");
    assert_eq!(links[2]["title"], "Other");
    assert_eq!(links[3]["title"], "Read more (extra-0.md · link 4)");
    assert_eq!(links[4]["title"], "Read more (extra-1.md · link 5)");
    assert_eq!(links.last().unwrap()["title"], "Additional 16");
    let revision = row["revision"].as_str().unwrap();
    let open = |chat: &str, rev: &str, i| {
        Documents::open_message_link(profile.clone(), project, chat, message, rev, i, until())
    };
    assert!(open(parked, revision, 0).is_err());
    assert!(open(task, revision, 20).is_err());
    assert!(
        open(task, revision, 2).is_err(),
        "Hard link crossing the selected folder was admitted"
    );
    // The selected response may arrive while the controller still owns a live
    // SQLite WAL. Leave a genuine committed frame visible until the link opens.
    let controller = rusqlite::Connection::open(Path::new(&data).join("musebench.sqlite")).unwrap();
    controller.execute_batch("PRAGMA wal_autocheckpoint=0; PRAGMA user_version=0").unwrap();
    assert!(std::fs::metadata(Path::new(&data).join("musebench.sqlite-wal")).unwrap().len()>32);
    let (owner, mut held) = open(task, revision, 0).unwrap();
    owner.verify(until()).unwrap();
    drop(controller);
    let mut actual = String::new();
    held.read_to_string(&mut actual).unwrap();
    assert_eq!(actual, expected["journal"].as_str().unwrap());
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(Path::new(&projects).join("Linked project/Reports/Journal 月.md"))
            .is_err()
    );
    let (_, mut ledger) = open(task, revision, 1).unwrap();
    actual.clear();
    ledger.read_to_string(&mut actual).unwrap();
    assert_eq!(actual, "First line\n");
    original("revise-snapshot", &[task, message]);
    assert!(
        owner.verify(until()).is_err(),
        "The current saved task row replaced the source link"
    );
    let changed = roots
        .read_bootstrap_history_page(task, None, false, until())
        .unwrap()
        .unwrap();
    let changed_row = changed["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == message)
        .unwrap();
    assert_eq!(changed_row["revision"], revision);
    assert!(changed_row.get("previewLinks").is_none());
    original("revise", &[task, message]);
    assert!(
        owner.verify(until()).is_err(),
        "Old message retained authority after revision changed"
    );
    assert!(open(task, revision, 0).is_err());
}
