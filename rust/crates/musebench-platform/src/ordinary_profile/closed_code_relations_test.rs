#[test]
fn offline_history_fork_and_linked_queue_reopen_and_match_original_authoring() {
    use super::super::closed_code_composer::{
        OrdinarySavedNavigation, OrdinarySavedRelations, SavedRelationAction,
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("linked-offline").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let run = |action: &str, args: &[&str]| {
        let result = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-chat-relations.mjs",
                action,
                &data,
                &projects,
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    let ids: serde_json::Value = serde_json::from_slice(&run("seed", &[])).unwrap();
    let project = ids["project"].as_str().unwrap();
    let manual = ids["manual"].as_str().unwrap();
    let queued = ids["queue"].as_str().unwrap();
    let cut = ids["cut"].as_str().unwrap();
    let until = || Instant::now() + Duration::from_secs(10);
    let review =
        |id: &str| OrdinarySavedRelations::load(profile.clone(), project, id, until()).unwrap();
    let m = review(manual);
    assert!(m.can_fork && m.messages.iter().any(|v| v.id == cut && v.role == "user"));
    let fork = m
        .create(
            &SavedRelationAction::Fork {
                message_id: Some(cut.into()),
            },
            until(),
        )
        .unwrap();
    assert!(m
        .create(
            &SavedRelationAction::Side {
                text: String::new()
            },
            until()
        )
        .is_err());
    let side = review(&fork)
        .create(
            &SavedRelationAction::Side {
                text: String::new(),
            },
            until(),
        )
        .unwrap();
    let sibling = review(&side)
        .create(
            &SavedRelationAction::Side {
                text: "Linked opening Σ\nwith a second line".into(),
            },
            until(),
        )
        .unwrap();
    OrdinarySavedNavigation::select(
        profile.clone(),
        Some(project),
        Some(&sibling),
        project,
        Some(queued),
        until(),
    )
    .unwrap();
    let source_queue = OrdinarySavedNavigation::review_queue(profile.clone(), project, queued, until()).unwrap();
    let q = review(queued);
    assert_eq!(q.queue.len(), 2);
    assert_eq!(q.queue[0].files, ["notes.txt"]);
    let row = &q.queue[0];
    assert_eq!(q.queued_side_index(&source_queue, &row.id, row.revision), Some(0));
    assert_eq!(q.queued_side_index(&source_queue, &row.id, row.revision + 1), None);
    assert!(source_queue.move_to_position(0, 0).is_none());
    assert!(source_queue.move_to_position(0, source_queue.rows.len()).is_none());
    assert!(matches!(source_queue.move_to_position(0, 1),
        Some(super::super::closed_code_composer::SavedQueueChange::Move { before: None, .. })));
    assert!(matches!(source_queue.move_to_position(1, 0),
        Some(super::super::closed_code_composer::SavedQueueChange::Move { before: Some(id), .. }) if id == row.id));
    assert!(q
        .create(
            &SavedRelationAction::QueuedSide {
                item: row.id.clone(),
                revision: row.revision + 1
            },
            until()
        )
        .is_err());
    let moved = q
        .create(
            &SavedRelationAction::QueuedSide {
                item: row.id.clone(),
                revision: row.revision,
            },
            until(),
        )
        .unwrap();
    let other = ids["other"].as_str().unwrap();
    let other_task = ids["otherTask"].as_str().unwrap();
    let active = (Some(project), Some(moved.as_str()));
    assert!(OrdinarySavedRelations::load_search_result(
        profile.clone(),
        active,
        other,
        other_task,
        "stale row",
        until()
    )
    .is_err());
    let inactive = OrdinarySavedRelations::load_search_result(
        profile.clone(),
        active,
        other,
        other_task,
        ids["updated"].as_str().unwrap(),
        until(),
    )
    .unwrap();
    assert!(inactive.queue.is_empty());
    let foreign = inactive
        .create(&SavedRelationAction::Fork { message_id: None }, until())
        .unwrap();
    run(
        "verify",
        &[
            project, manual, queued, cut, &fork, &side, &sibling, &moved, other, other_task,
            &foreign,
        ],
    );
}

#[test]
fn queued_side_rejects_a_changed_item_then_accepts_a_fresh_review() {
    use super::super::closed_code_composer::{OrdinarySavedNavigation, OrdinarySavedRelations, SavedQueueChange, SavedRelationAction};
    use std::{process::Command, time::{Duration, Instant}};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("linked-stale-queue").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let output = Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-chat-relations.mjs", "seed", &data, &projects]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let ids: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let project = ids["project"].as_str().unwrap();
    let task = ids["queue"].as_str().unwrap();
    let until = || Instant::now() + Duration::from_secs(10);
    let manual = ids["manual"].as_str().unwrap();
    OrdinarySavedNavigation::select(profile.clone(), Some(project), Some(manual), project, Some(task), until()).unwrap();
    let active = OrdinarySavedNavigation::review_queue(profile.clone(), project, task, until()).unwrap();
    let review = OrdinarySavedRelations::load(profile.clone(), project, task, until()).unwrap();
    let item = review.queue[0].id.clone();
    let revision = review.queue[0].revision;
    OrdinarySavedNavigation::change_queue(profile.clone(), active, SavedQueueChange::BeginEdit(item.clone()), until()).unwrap();
    let editing = OrdinarySavedNavigation::review_queue(profile.clone(), project, task, until()).unwrap();
    OrdinarySavedNavigation::change_queue(profile.clone(), editing, SavedQueueChange::EditPrompt {
        item: item.clone(), text: "Updated queued prompt".into(), mode: "chat".into(),
    }, until()).unwrap();
    // Each read opens a fresh database connection, as a later session would.
    let read_state = || {
        let db = rusqlite::Connection::open(Path::new(&data).join("musebench.sqlite")).unwrap();
        let source: String = db.query_row("SELECT json FROM tasks WHERE id=?1", [task], |r| r.get(0)).unwrap();
        let draft: String = db.query_row("SELECT json FROM code_drafts WHERE draft_key=?1", [format!("{project}:{task}")], |r| r.get(0)).unwrap();
        let count: i64 = db.query_row("SELECT count(*) FROM tasks", [], |r| r.get(0)).unwrap();
        (serde_json::from_str::<serde_json::Value>(&source).unwrap(), serde_json::from_str::<serde_json::Value>(&draft).unwrap(), count)
    };
    let before = read_state();
    assert!(review.create(&SavedRelationAction::QueuedSide { item: item.clone(), revision }, until()).is_err());
    assert_eq!(read_state(), before);
    let fresh_queue = OrdinarySavedNavigation::review_queue(profile.clone(), project, task, until()).unwrap();
    assert!(fresh_queue.rows.iter().any(|row| row.id == item && row.revision == revision + 1));
    let fresh = OrdinarySavedRelations::load(profile.clone(), project, task, until()).unwrap();
    let fresh_revision = fresh.queue.iter().find(|row| row.id == item).unwrap().revision;
    assert_eq!(fresh_revision, revision + 1);
    let selected = before.0["promptQueue"].as_array().unwrap().iter()
        .find(|row| row["id"] == item).unwrap().clone();
    let expected_remaining: Vec<_> = before.0["promptQueue"].as_array().unwrap().iter()
        .filter(|row| row["id"] != item).cloned().collect();
    let child = fresh.create(&SavedRelationAction::QueuedSide { item, revision: fresh_revision }, until()).unwrap();
    let after = read_state();
    assert_eq!(after.0["promptQueue"].as_array().unwrap(), &expected_remaining);
    assert_eq!(after.1, before.1);
    assert_eq!(after.2, before.2 + 1);
    let db = rusqlite::Connection::open(Path::new(&data).join("musebench.sqlite")).unwrap();
    let raw: String = db.query_row("SELECT json FROM tasks WHERE id=?1", [&child], |r| r.get(0)).unwrap();
    let child_row: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(child_row["chatRelation"]["parentTaskId"], task);
    let raw: String = db.query_row("SELECT json FROM code_drafts WHERE draft_key=?1", [format!("{project}:{child}")], |r| r.get(0)).unwrap();
    let moved: serde_json::Value = serde_json::from_str(&raw).unwrap();
    for field in ["text", "mode", "files", "images", "annotations"] {
        let expected = selected.get(field).cloned().unwrap_or_else(|| serde_json::json!([]));
        assert_eq!(moved[field], expected, "{field}");
    }
}

#[test]
fn linked_history_search_fences_chat_and_anchor_without_selecting_or_writing() {
    use super::super::closed_code_composer::OrdinarySavedRelations;
    use std::{process::Command, time::{Duration, Instant}};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("linked-history-search").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let seed = Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-chat-relations.mjs", "seed", &data, &projects]).output().unwrap();
    assert!(seed.status.success(), "{}", String::from_utf8_lossy(&seed.stderr));
    let ids: serde_json::Value = serde_json::from_slice(&seed.stdout).unwrap();
    let project = ids["project"].as_str().unwrap();
    let task = ids["manual"].as_str().unwrap();
    let other = ids["other"].as_str().unwrap();
    let until = || Instant::now() + Duration::from_secs(10);
    let transcript = OrdinarySavedRelations::read_linked_history(profile.clone(), project, task, None, None, until()).unwrap();
    let updated = transcript["owner"]["updatedAt"].as_str().unwrap();
    let archived = transcript["owner"]["archived"].as_bool().unwrap();
    let anchor = transcript["messages"].as_array().unwrap().iter()
        .find(|row| row["text"].as_str().is_some_and(|s| s.contains("First saved note"))).unwrap();
    let id = anchor["id"].as_str().unwrap();
    let revision = anchor["revision"].as_str().unwrap();
    let db_path = Path::new(&data).join("musebench.sqlite");
    let before = std::fs::read(&db_path).unwrap();
    let find = |project: &str, stamp: &str, archived: bool, id: &str, revision: &str| {
        OrdinarySavedRelations::find_linked_history(profile.clone(), project, task, (stamp, archived),
            (id, revision, 0), "First", true, until())
    };
    let found = find(project, updated, archived, id, revision).unwrap();
    assert_eq!(found["hit"]["messageId"], id);
    assert_eq!(found["messageRevision"], revision);
    assert!(find(other, updated, archived, id, revision).is_err());
    assert!(find(project, "stale-update", archived, id, revision).is_err());
    assert!(find(project, updated, !archived, id, revision).is_err());
    assert!(find(project, updated, archived, id, &"0".repeat(64)).is_err());
    assert!(find(project, updated, archived, "missing-message", revision).is_err());
    assert_eq!(std::fs::read(&db_path).unwrap(), before);
    let after = OrdinarySavedRelations::read_linked_history(profile, project, task, None, None, until()).unwrap();
    assert_eq!(after["owner"]["id"], transcript["owner"]["id"]);
    assert_eq!(after["messages"], transcript["messages"]);
}
