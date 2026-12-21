#[test]
fn cold_workflow_library_and_paused_phases_match_original_controller() {
    use super::super::closed_code_composer::{
        ColdComposerError, OrdinarySavedNavigation as Nav, SavedWorkflowChange as Change,
    };
    use serde_json::{Value, json};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-workflows").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let node = |op, project, task| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-workflows.mjs",
                op,
                &data,
                &projects,
                project,
                task,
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
    let ids: Value = serde_json::from_slice(&node("seed", "", "")).unwrap();
    let p = ids["project"].as_str().unwrap();
    let t = ids["task"].as_str().unwrap();
    let end = || Instant::now() + Duration::from_secs(8);
    let view = || Nav::workflows(profile.clone(), p, Some(t), end()).unwrap();
    let apply = |v, a| Nav::change_workflow(profile.clone(), v, a, end());
    let v = view();
    assert_eq!(v.library.len(), 4);
    assert_eq!(v.queue.as_ref().unwrap().len(), 0);
    let w = json!({"id":"rust-workflow","title":"Keep Ω","scope":[".","src/é"],"checks":["Inspect 月","Review sources"],
        "phases":[{"title":"Prepare","instructions":"Review the objective.\nKeep the quoted \"value\".","budget":"standard","requiredChecks":["unit:core"]},{"title":"Check","instructions":"Record evidence.","budget":"deep"}]});
    apply(v.clone(), Change::Save(w.clone())).unwrap();
    assert_eq!(
        apply(v, Change::Delete("rust-workflow".into())),
        Err(ColdComposerError::Stale)
    );
    let queue = |id: &str, w: &str| Change::Queue {
        workflow: w.into(),
        request: id.into(),
        objective: "Plan Ω and 月".into(),
    };
    apply(view(), queue("rust-request", "rust-workflow")).unwrap();
    assert_eq!(
        apply(view(), queue("rust-request", "rust-workflow")),
        Err(ColdComposerError::Stale)
    );
    // Simulate a restart after the database committed but before the first
    // caller received its acknowledgement. A fresh UI request ID is not
    // permission to enqueue a second copy of the same held steps.
    let mut restored = view();
    assert_eq!(restored.pending_steps().len(), 2);
    assert!(restored.confirms_held_run("rust-workflow", "Plan Ω and 月", "rust-request"));
    assert!(!restored.confirms_held_run("rust-workflow", "Plan Ω and 月", "retry"));
    assert!(!restored.confirms_held_run("rust-workflow", "Another objective", "rust-request"));
    assert!(
        restored
            .pending_steps()
            .iter()
            .all(|(id, _)| id == "rust-request")
    );
    assert_eq!(
        restored.prior_workflow("rust-workflow", "Plan Ω and 月"),
        Some(("rust-request", true))
    );
    assert_eq!(
        restored.prior_workflow("rust-workflow", "Another objective"),
        None
    );
    assert_eq!(
        restored.choose_new_run("rust-workflow", "Plan Ω and 月", "rust-request", "retry"),
        Err(ColdComposerError::Stale)
    );
    assert_eq!(
        apply(restored, queue("retry", "rust-workflow")),
        Err(ColdComposerError::Stale)
    );
    assert_eq!(view().queue.unwrap().len(), 2);
    node("inspect", p, t);
    let v = view();
    assert_eq!(v.library.last().unwrap()["title"], "Updated by original");
    let queued_before = v.queue.clone().unwrap();
    let pending_before = v.pending_steps().to_vec();
    apply(v, Change::Delete("rust-workflow".into())).unwrap();
    let after_delete = view();
    assert_eq!(after_delete.queue.as_ref().unwrap(), &queued_before);
    assert_eq!(after_delete.pending_steps(), pending_before.as_slice());
    assert!(after_delete.has_receipt("rust-request"));
    node("removed", p, t);
    // Removing the queued steps does not erase their acceptance receipt.
    // A distinct run must be explicitly chosen against that receipt.
    for _ in 0..2 {
        let saved = Nav::review_queue(profile.clone(), p, t, end()).unwrap();
        let item = saved.rows[0].id.clone();
        Nav::change_queue(
            profile.clone(),
            saved,
            crate::ordinary_profile::SavedQueueChange::Remove(item),
            end(),
        )
        .unwrap();
    }
    apply(view(), Change::Save(w)).unwrap();
    let cleared = view();
    assert_eq!(
        cleared.prior_workflow("rust-workflow", "Plan Ω and 月"),
        Some(("rust-request", false))
    );
    assert_eq!(
        apply(cleared.clone(), queue("new-request", "rust-workflow")),
        Err(ColdComposerError::Stale)
    );
    let mut cleared = view();
    cleared
        .choose_new_run(
            "rust-workflow",
            "Plan Ω and 月",
            "rust-request",
            "new-request",
        )
        .unwrap();
    apply(cleared, queue("new-request", "rust-workflow")).unwrap();
    assert!(view().confirms_held_run("rust-workflow", "Plan Ω and 月", "new-request"));
}
