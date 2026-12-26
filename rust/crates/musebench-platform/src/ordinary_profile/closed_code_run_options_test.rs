#[test]
fn saved_chat_model_reset_requires_matching_override_and_keeps_the_exact_draft() {
    use super::super::closed_code_composer::{
        ColdComposerError, OrdinarySavedComposer, OrdinarySavedNavigation as Nav,
        SavedExecReview, SavedOptionChange as Change,
    };
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("chat-reset-model").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    roots.initialize_new_controller().unwrap();
    let until = || Instant::now() + Duration::from_secs(10);
    let project = Nav::create_project(profile.clone(), None, None, "Studio", "", "", until()).unwrap();
    let task = Nav::create_disconnected_muse(profile.clone(), &project, None, "A draft", until()).unwrap();
    let read = || Nav::review_run_options(profile.clone(), &project, &task, until()).unwrap();
    let open = || OrdinarySavedComposer::open(profile.clone(), &project, &task, until()).unwrap();
    let reset = |id: &str| Change::ProviderDefault { expected: id.to_owned() };
    let initial = read();
    assert_eq!(initial.model, None);
    Nav::change_run_option(profile.clone(), initial, Change::Model {
        id: "muse-spark-1.3".into(), reasoning: "medium".into(),
    }, until()).unwrap();
    let mut draft = open();
    draft.save_text("Keep this draft Ω.", "chat", until()).unwrap();
    let previous = read();
    assert_eq!(previous.model.as_deref(), Some("muse-spark-1.3"));
    assert!(matches!(draft.change_chat_control(profile.clone(), reset("wrong"), until()),
        Err(ColdComposerError::Unsupported)));
    assert_eq!(read().model, previous.model);
    let changed = draft.change_chat_control(profile.clone(), reset("muse-spark-1.3"), until()).unwrap();
    assert_eq!(draft.view(), changed.view());
    assert_eq!(changed.view().text, "Keep this draft Ω.");
    let after = read();
    assert!(after.model.is_none());
    assert_eq!(after.approval, previous.approval);
    assert_eq!(after.reasoning, previous.reasoning);
    assert_eq!(after.budget, previous.budget);
    assert!(matches!(draft.change_chat_control(profile.clone(), reset("muse-spark-1.3"), until()),
        Err(ColdComposerError::Stale)));
    let review = SavedExecReview::load(profile.clone(), &project, &task, until()).unwrap();
    assert!(review.input().model.is_none());
    assert_eq!(review.input().draft_text, changed.view().text);
}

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
