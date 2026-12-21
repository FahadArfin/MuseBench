#[test]
fn app_status_compares_all_project_metadata_with_original_client_and_service() {
    use super::super::ordinary_control_relay::OrdinaryControlRelay;
    use serde_json::{json, Value};
    use std::{
        process::Command,
        sync::atomic::{AtomicUsize, Ordering},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("all-project-status").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let run = |action: &str| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-control-all-chats.mjs",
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
        out.stdout
    };
    let ids: Value = serde_json::from_slice(&run("seed")).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let generation = calls.clone();
    let active = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let peer = active.clone();
    let relay=OrdinaryControlRelay::enable(profile,Arc::new(move |_|{
        let n=generation.load(Ordering::Acquire);
        if n!=0 {generation.fetch_add(1,Ordering::AcqRel);}
        Some(json!({"windowGeneration":if n>1 {"window-b"} else {"window-a"},
            "selectedProjectId":ids["project"],"selectedTaskId":ids["task"],"runtime":{"status":if peer.load(Ordering::Acquire) {"running"} else {"disconnected"}},
            "heldChatActivity":if peer.load(Ordering::Acquire) {json!([{"projectId":ids["parked"]["projectId"],"taskId":ids["parked"]["id"],"runId":"owned-parked-run","status":"waiting"},{"projectId":ids["project"],"taskId":ids["task"],"runId":"absent-run","status":"waiting"}])}else{json!([])},
            "chatsScope":"current-project-unarchived-sidebar","chats":[],"chatsTruncated":false}))
    })).unwrap();
    run("read");
    active.store(true, Ordering::Release);
    run("owned");
    run("fallback");
    calls.store(1, Ordering::Release);
    run("stale");
    drop(relay);
}
