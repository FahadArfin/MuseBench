#[test]
fn saved_chat_run_options_match_original_and_preserve_queue_options() {
    use super::super::closed_code_composer::{
        ColdComposerError, OrdinarySavedNavigation as Nav, SavedOptionChange as Change,
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("saved-options").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(6);
    let run = |helper: &str, action: &str, ids: &[&str]| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{helper}.mjs"))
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
    let project = ids["projects"][1].as_str().unwrap();
    let task = ids["chats"][3].as_str().unwrap();
    run("native-cold-run-options", "original", &[task]);
    let read = || Nav::review_run_options(profile.clone(), project, task, until()).unwrap();
    let change = |review, patch| Nav::change_run_option(profile.clone(), review, patch, until());
    let source = read();
    assert_eq!(source.model.as_deref(), Some("saved:model-v1"));
    assert!(source.budget.is_none());
    assert_eq!(
        change(source.clone(), Change::Approval("sometimes".into())),
        Err(ColdComposerError::Unsupported)
    );
    let draft = super::super::closed_code_composer::OrdinarySavedComposer::open(
        profile.clone(), project, task, until(),
    ).unwrap();
    let changed = draft.change_chat_control(profile.clone(), Change::Approval("auto".into()), until()).unwrap();
    assert_eq!(draft.view(), changed.view());
    assert_eq!(changed.chat_controls().unwrap().0, "auto");
    assert!(matches!(
        draft.change_chat_control(profile.clone(), Change::Reasoning("low".into()), until()),
        Err(ColdComposerError::Stale)
    ));
    assert_eq!(
        change(source, Change::Reasoning("low".into())),
        Err(ColdComposerError::Stale)
    );
    let current = read();
    assert_eq!(current.reasoning, "high");
    assert!(current.budget.is_none());
    let next = changed.change_chat_control(profile.clone(), Change::Reasoning("xhigh".into()), until()).unwrap();
    assert_eq!(next.chat_controls().unwrap().1, "xhigh");
    assert_eq!(next.view(), changed.view());
    change(read(), Change::Budget("deep".into())).unwrap();
    run("native-cold-run-options", "verify", &[task]);
}
