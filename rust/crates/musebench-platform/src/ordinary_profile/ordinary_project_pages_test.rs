#[test]
fn saved_project_pages_reopen_a_chat_outside_the_first_hundred_folders() {
    use super::super::closed_code_composer::OrdinarySavedNavigation;
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("project-pages").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let run = |script: &str, action: &str, ids: &[&str]| {
        let out = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{script}.mjs"))
            .args([action, &data, &projects])
            .args(ids)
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
    let source = ids["projects"][1].as_str().unwrap();
    let other = ids["projects"][0].as_str().unwrap();
    let active = ids["chats"][3].as_str().unwrap();
    let wanted = ids["chats"][1].as_str().unwrap();
    let args = [source, other, wanted];
    let script = "native-cold-project-pages";
    let expected: Vec<String> = serde_json::from_slice(&run(script, "seed", &args)).unwrap();
    let until = || Instant::now() + Duration::from_secs(2);
    let cold = crate::process::OrdinaryWorker::open_bootstrap_sidebar(profile.clone(), until())
        .unwrap()
        .unwrap();
    assert_eq!(cold["active"]["projectId"], source);
    assert_eq!(cold["projectPage"]["start"], 900);
    assert_eq!(cold["projects"][99]["id"], source);
    assert!(cold["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["id"] == active));
    let rev = cold["projectPage"]["revision"].as_str().unwrap();
    let mut found = Vec::new();
    for start in (0..1000).step_by(100) {
        let page = roots
            .read_bootstrap_project_page(None, start, Some(rev), until())
            .unwrap()
            .unwrap();
        let rows = page["projects"].as_array().unwrap();
        assert_eq!(rows.len(), 100);
        assert_eq!(page["projectPage"]["start"], start);
        found.extend(rows.iter().map(|v| v["id"].as_str().unwrap().to_owned()));
    }
    assert_eq!(found, expected);
    let all = roots
        .search_bootstrap_project_chats("", false, Instant::now() + Duration::from_secs(4))
        .unwrap()
        .unwrap();
    assert_eq!(all["total"], 115);
    assert_eq!(all["items"].as_array().unwrap().len(), 100);
    let unique = roots
        .search_bootstrap_project_chats(
            "Project journal 110",
            false,
            Instant::now() + Duration::from_secs(4),
        )
        .unwrap()
        .unwrap();
    assert_eq!(unique["total"], 1);
    assert_eq!(unique["items"][0]["id"], "folder-chat-110");
    let status = roots
        .control_status_chats(Some(source), Some(active), until())
        .unwrap()
        .unwrap();
    let status: serde_json::Value = serde_json::from_str(
        &status
            .merge(serde_json::json!({"selectedTaskId":active}))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status["chatsScope"], "all-admitted-projects");
    assert_eq!(status["chatsTruncated"], true);
    assert_eq!(status["chats"].as_array().unwrap().len(), 100);

    run(script,"missing-folder",&args);
    assert!(roots
        .search_bootstrap_project_chats(
            "Project journal 110",
            false,
            Instant::now() + Duration::from_secs(4)
        )
        .is_err());
    assert!(roots
        .control_status_chats(Some(source), Some(active), until())
        .is_err());
    run(script,"restore-folder",&args);
    let prev = roots
        .read_bootstrap_project_page(None, 800, Some(rev), until())
        .unwrap()
        .unwrap();
    assert_eq!(prev["projects"][0]["id"], expected[800]);
    let search = roots
        .read_bootstrap_project_page(Some(other), 0, None, until())
        .unwrap()
        .unwrap();
    assert_eq!(search["projectPage"]["start"], 500);
    assert!(search["projects"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["id"] == other));
    assert!(roots
        .read_bootstrap_history(wanted, None, until())
        .unwrap()
        .is_some());
    OrdinarySavedNavigation::select(
        profile.clone(),
        Some(source),
        Some(active),
        other,
        Some(wanted),
        until(),
    )
    .unwrap();
    let cold = crate::process::OrdinaryWorker::open_bootstrap_sidebar(profile.clone(), until())
        .unwrap()
        .unwrap();
    assert_eq!(
        cold["active"],
        serde_json::json!({"projectId":other,"taskId":wanted})
    );
    assert_eq!(cold["projectPage"]["start"], 500);
    assert!(roots
        .read_bootstrap_project_page(None, 0, Some(rev), until())
        .is_err());
    run(script, "clear-order", &args);
    let cold = roots.read_bootstrap_sidebar(until()).unwrap().unwrap();
    assert_eq!(cold["projectPage"]["start"], 0);
    assert_eq!(cold["projects"][0]["id"], other);
    run(script, "reopen", &args);
}
