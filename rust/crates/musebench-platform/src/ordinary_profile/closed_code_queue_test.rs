#[test]
fn cold_queue_edits_original_saved_prompts_without_delivery() {
    use super::super::closed_code_composer::{
        ColdComposerError, OrdinarySavedNavigation as Nav, SavedQueueChange as Change,
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-queue").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let node = |op, project, task| {
        let result = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-queue.mjs",
                op,
                &data,
                &projects,
                project,
                task,
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    let ids: serde_json::Value = serde_json::from_slice(&node("seed", "", "")).unwrap();
    let p = ids["projectId"].as_str().unwrap();
    let t = ids["taskId"].as_str().unwrap();
    let d = || Instant::now() + Duration::from_secs(5);
    let first = Nav::review_queue(profile.clone(), p, t, d()).unwrap();
    // Replace the project between sessions. The ordinary owner keeps root
    // leases for its entire lifetime, including the project parent.
    drop(roots);
    drop(profile);
    let reopen = || Arc::new(reopen_inner(
        &fixture.root.join("cold-queue"),
        PolicySource::Test(fixture.local.clone(), fixture.roaming.clone()),
    ).unwrap());
    assert!(first.rows[0].attachments);
    assert_eq!(first.draft_files, ["note.txt"]);
    assert_eq!(first.draft.as_ref().unwrap().1, "plan");
    // The database and displayed path stay unchanged while the workspace is
    // replaced. A saved review cannot inspect or mutate against that new owner.
    let workspace = Path::new(&projects).join("QueueProject");
    let original = Path::new(&projects).join("QueueProject-original");
    fs::rename(&workspace, &original).expect("move original after releasing owner");
    fs::create_dir(&workspace).unwrap();
    let replacement = reopen();
    let mut stale = first.clone();
    assert_eq!(stale.review_prompt_attachments(replacement.clone(), &first.rows[0].id, d()), Err(ColdComposerError::Stale));
    assert_eq!(Nav::change_queue(replacement, first.clone(), Change::SetEnabled(false), d()), Err(ColdComposerError::Stale));
    fs::remove_dir(&workspace).unwrap();
    fs::rename(&original, &workspace).expect("restore original after releasing replacement");
    let profile = reopen();
    let open = || Nav::review_queue(profile.clone(), p, t, d()).unwrap();
    let apply = |review, action| Nav::change_queue(profile.clone(), review, action, d());
    apply(first.clone(), Change::AddDraft).unwrap();
    assert_eq!(
        apply(first, Change::AddDraft),
        Err(ColdComposerError::Stale)
    );
    let view = open();
    let before = view.rows[0].id.clone();
    let moved = view.rows[1].id.clone();
    assert_eq!(view.rows[1].text, "Future 月 plan");
    assert!(view.draft.is_none());
    apply(
        view,
        Change::Move {
            item: moved,
            before: Some(before.clone()),
        },
    )
    .unwrap();
    apply(open(), Change::BeginEdit(before.clone())).unwrap();
    let baseline = open();
    let mode = baseline.rows.iter().find(|r| r.id == before).unwrap().mode.clone();
    let observed = Change::EditPrompt { item: before.clone(), text: "Native edited Ω".into(), mode };
    assert!(!baseline.observes_prompt_edit(&baseline, &observed));
    apply(
        baseline.clone(),
        Change::Edit {
            item: before.clone(),
            text: "Native edited Ω".into(),
        },
    )
    .unwrap();
    let edited = open();
    assert!(baseline.observes_prompt_edit(&edited, &observed));
    let wrong_text = Change::EditPrompt { item: before.clone(), text: "Different".into(), mode: edited.rows.iter().find(|r| r.id == before).unwrap().mode.clone() };
    assert!(!baseline.observes_prompt_edit(&edited, &wrong_text));
    let wrong_item = Change::EditPrompt { item: "other".into(), text: "Native edited Ω".into(), mode: edited.rows.iter().find(|r| r.id == before).unwrap().mode.clone() };
    assert!(!baseline.observes_prompt_edit(&edited, &wrong_item));
    assert!(!baseline.same_prompt_baseline(&edited, &before));
    node("verify", p, t);
    let view = open();
    assert!(!baseline.observes_prompt_edit(&view, &observed));
    assert_eq!(view.rows[2].text, "Queued by original");
    let id = view.rows[2].id.clone();
    apply(view, Change::Remove(id)).unwrap();
    apply(open(), Change::SetEnabled(false)).unwrap();
    assert!(!open().enabled);
    node("done", p, t);
}


#[test]
fn cold_handoff_confirms_lost_acknowledgement_without_duplicate_delivery() {
    use super::super::closed_code_composer::{
        OrdinarySavedNavigation as Nav, OrdinarySavedRelations, SavedQueueChange as Change,
        SavedRelationAction,
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-handoff").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let result = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args([
            "test/fixtures/native-cold-queue.mjs",
            "seed",
            &data,
            &projects,
            "",
            "",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "original queue seed failed");
    let ids: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let project = ids["projectId"].as_str().unwrap();
    let source = ids["taskId"].as_str().unwrap();
    let until = || Instant::now() + Duration::from_secs(10);

    let target = OrdinarySavedRelations::load(profile.clone(), project, source, until())
        .unwrap()
        .create(&SavedRelationAction::Side { text: String::new() }, until())
        .unwrap();
    let empty_target = Nav::review_queue(profile.clone(), project, &target, until()).unwrap();
    assert!(empty_target.rows.is_empty());
    Nav::select(profile.clone(), Some(project), Some(&target), project, Some(source), until())
        .unwrap();

    let source_queue = Nav::review_queue(profile.clone(), project, source, until()).unwrap();
    let index = source_queue.handoff_recipients()
        .position(|(id, _, _)| id == target.as_str()).unwrap();
    let review = source_queue.review_handoff(profile.clone(), index, until()).unwrap();
    assert_eq!(review.handoff_details().unwrap().4, 0);
    let text = "Reviewed context from the disconnected source";
    let preview = review.handoff_preview(text).unwrap();
    assert!(!review.handoff_confirmed(profile.clone(), text, until()).unwrap_or(false));

    // Commit once, then lose the reply at the caller boundary. The original
    // review and exact text are retained for receipt checks, never resubmitted.
    let _lost_reply = Nav::change_queue(
        profile.clone(),
        review.clone(),
        Change::Handoff { text: text.into() },
        until(),
    );
    assert!(review.handoff_confirmed(profile.clone(), text, until()).unwrap());
    assert!(review.handoff_confirmed(profile.clone(), text, until()).unwrap());

    Nav::select(profile.clone(), Some(project), Some(source), project, Some(&target), until())
        .unwrap();
    let saved = Nav::review_queue(profile, project, &target, until()).unwrap();
    assert!(saved.held);
    assert_eq!(saved.rows.len(), 1);
    assert_eq!(saved.rows[0].text, preview);
    assert_eq!(saved.rows[0].mode, "chat");
    assert_eq!(saved.rows[0].delivery, "ready");
    assert!(saved.rows[0].handoff_from.is_some());
}
