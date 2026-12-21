#[test]
fn explicitly_reviewed_first_queued_plan_keeps_siblings_and_original_draft() {
    exercise_explicit_queued_prompt(0, false);
}

#[test]
fn explicitly_reviewed_middle_queued_plan_keeps_order_and_recovers_only_selected_row() {
    exercise_explicit_queued_prompt(1, false);
}

#[test]
fn explicitly_reviewed_middle_queued_chat_keeps_order_and_recovers_only_selected_row() {
    exercise_explicit_queued_prompt(1, true);
}

fn exercise_explicit_queued_prompt(position: usize, chat: bool) {
    use crate::ordinary_profile::{OrdinarySavedNavigation as Nav, SavedExecReview};
    use crate::process::{RestrictedTurnFault, RestrictedTurnOutcome};
    use musebench_core::exec_events::{RestrictedMode, RestrictedTurnFold};
    use serde_json::{Value, json};
    use std::{
        path::Path,
        process::Command,
        time::{Duration, Instant},
    };
    for outcome in ["completed", "rejected", "unknown"] {
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create("explicit-queued-plan").unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let deadline = || Instant::now() + Duration::from_secs(9);
        let run = |helper: &str, action: &str, args: &[&str]| {
            let out = Command::new("node")
                .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .arg(format!("test/fixtures/{helper}.mjs"))
                .args([action, &data, &projects])
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            serde_json::from_slice::<Value>(&out.stdout).unwrap()
        };
        let setup = run("native-cold-navigation", "seed", &[]);
        let project = setup["projects"][1].as_str().unwrap();
        let task = Nav::create_disconnected_muse(
            profile.clone(),
            project,
            setup["chats"][3].as_str(),
            "Queued plan test",
            deadline(),
        )
        .unwrap();
        let seed = if chat { "seed-middle-chat" } else if position == 0 { "seed" } else { "seed-middle" };
        let source = run("native-cold-queued-plan", seed, &[&task]);
        let q = Nav::review_queue(profile.clone(), project, &task, deadline()).unwrap();
        let load = |queue: &crate::ordinary_profile::SavedQueue| {
            if chat {
                SavedExecReview::load_selected_queue_chat(profile.clone(), project, &task, queue, position, deadline())
            } else if position == 0 {
                SavedExecReview::load_queue_head(profile.clone(), project, &task, queue, deadline())
            } else {
                SavedExecReview::load_selected_queue_plan(profile.clone(), project, &task, queue, position, deadline())
            }
        };
        if position != 0 {
            assert_eq!(q.rows.len(), 3);
            let mut reordered = q.clone();
            reordered.rows.swap(0, 2);
            assert!(load(&reordered).is_err());
            assert!(SavedExecReview::load_selected_queue_plan(
                profile.clone(), project, &task, &q, q.rows.len(), deadline(),
            ).is_err());
            assert!(SavedExecReview::load_selected_queue_plan(
                profile.clone(), project, &task, &q, 2, deadline(),
            ).is_err());
        }
        let review = load(&q).unwrap();
        assert_eq!(review.queued_plan_position(), (!chat).then_some(position));
        assert_eq!(review.queued_chat_position(), chat.then_some(position));
        assert_eq!(review.is_queued_plan(), !chat);
        assert_eq!(review.input().reasoning, "low");
        assert_eq!(review.input().prompt, source["prompt"]);
        assert_eq!(review.input().budget.as_deref(), Some("standard"));
        let binary = std::env::current_exe().unwrap();
        let mut active = review
            .prepare(binary.to_str().unwrap(), Some("1.4.14"), deadline())
            .unwrap();
        assert!(load(&q).is_err());
        match outcome {
            "unknown" => {
                drop(active);
                let orphan = SavedExecReview::latest(profile.clone(), project, &task, deadline())
                    .unwrap()
                    .unwrap();
                assert_eq!(orphan.acceptance, "unknown");
                let again = SavedExecReview::latest(profile.clone(), project, &task, deadline()).unwrap().unwrap();
                assert_eq!(again.prompt_id, orphan.prompt_id);
                let db = rusqlite::Connection::open_with_flags(
                    Path::new(&data).join("musebench.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                ).unwrap();
                let count: i64 = db.query_row(
                    "SELECT count(*) FROM activity_inbox WHERE task_id=?1 AND source='run' AND source_id=?2 AND kind='run_attention' AND read_at IS NULL",
                    rusqlite::params![task, orphan.prompt_id], |row| row.get(0),
                ).unwrap();
                assert_eq!(count, 1);
                let reason: String = db.query_row(
                    "SELECT json_extract(run.value,'$.reason') FROM tasks t, json_each(t.json,'$.runs') run WHERE t.id=?1 AND json_extract(run.value,'$.id')=?2",
                    rusqlite::params![task, orphan.prompt_id], |row| row.get(0),
                ).unwrap();
                assert!(reason.contains("Delivery is unknown") && reason.contains("queue is paused"));
                drop(db);
                let held = Nav::review_queue(profile.clone(), project, &task, deadline()).unwrap();
                assert_eq!(held.rows[position].delivery, "unknown");
                assert!(load(&held).is_err());
            }
            _ => {
                let accepted = outcome == "completed";
                let mode = if chat { RestrictedMode::ChatNoShell } else { RestrictedMode::Plan };
                let mut fold = RestrictedTurnFold::new(mode, None);
                if accepted {
                    active.mark_dispatched(deadline()).unwrap();
                    let mut seq = [0, 0];
                    for raw in include_str!("../../../../../test/fixtures/native-mcp-startup.jsonl")
                        .lines()
                    {
                        let mut v: Value = serde_json::from_str(raw).unwrap();
                        if !matches!(
                            v["payload_type"].as_str(),
                            Some(
                                "runtime.command.accepted"
                                    | "session.run.linked"
                                    | "run.model.configured"
                                    | "turn.input.user"
                                    | "run.lifecycle.started"
                                    | "run.output.delta"
                                    | "run.usage"
                                    | "run.terminal.completed"
                            )
                        ) {
                            continue;
                        }
                        let stream = usize::from(v["stream"]["kind"] != "session");
                        seq[stream] += 1;
                        v["sequence"] = json!(seq[stream]);
                        fold.accept(v.to_string().as_bytes()).unwrap();
                        active.observe(&fold, deadline()).unwrap();
                    }
                }
                let result = active
                    .finish(
                        fold,
                        &RestrictedTurnOutcome {
                            dispatched: accepted,
                            exit_code: accepted.then_some(0),
                            fault: (!accepted).then_some(RestrictedTurnFault::Rejected),
                            cleanup_confirmed: true,
                        },
                        deadline(),
                    )
                    .unwrap();
                assert_eq!(result.result, outcome);
            }
        }
        assert_eq!(
            run("native-cold-queued-plan", "verify", &[&task, outcome]),
            true
        );
    }
}

#[test]
fn retained_queue_preview_checks_image_and_selected_task_without_edit_grant() {
    use crate::ordinary_profile::OrdinarySavedNavigation as Nav;
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::time::{Duration, Instant};
    let until = || Instant::now() + Duration::from_secs(10);
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("retained-queue-image").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let output = std::process::Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args([
            "test/fixtures/native-cold-navigation.mjs",
            "seed",
            &data,
            &projects,
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let seed: Value = serde_json::from_slice(&output.stdout).unwrap();
    let project = seed["projects"][1].as_str().unwrap();
    let task = Nav::create_disconnected_muse(
        profile.clone(),
        project,
        seed["chats"][3].as_str(),
        "Preview queue",
        until(),
    )
    .unwrap();
    let directory = Path::new(&data)
        .join("code-images")
        .join(format!("{:x}", Sha256::digest(project.as_bytes())));
    std::fs::create_dir_all(&directory).unwrap();
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(8, 6)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let png = bytes.into_inner();
    let id = format!("{:x}", Sha256::digest(&png));
    let file = directory.join(format!("{id}.png"));
    std::fs::write(&file, &png).unwrap();
    let update = |text: &str| {
        let db = rusqlite::Connection::open(Path::new(&data).join("musebench.sqlite")).unwrap();
        let raw: String = db
            .query_row("SELECT json FROM tasks WHERE id=?1", [&task], |r| r.get(0))
            .unwrap();
        let mut record: Value = serde_json::from_str(&raw).unwrap();
        record["runs"] = json!([{"status":"completed","id":"finished"}]);
        record["queuePaused"] = json!(true);
        record["queueHold"] = json!(true);
        record["promptQueue"] = json!([{"id":"saved","revision":7,"text":text,"mode":"chat",
            "files":[{"path":"missing/never-opened.txt","hash":"a".repeat(64)}],
            "annotations":[{"id":"note-1","page":"https://example.invalid/review?private=1",
                "target":{"selector":"html > body > main","tag":"main","title":"","text":"Saved",
                    "rect":{"x":0,"y":0,"width":1,"height":1}},"note":"Review this."}],
            "images":[{"name":"Fixture","id":id,"mime":"image/png","bytes":png.len()}]
        }]);
        let raw = record.to_string();
        db.execute(
            "UPDATE tasks SET json=?1 WHERE id=?2",
            rusqlite::params![&raw, &task],
        )
        .unwrap();
        db.execute(
            "UPDATE app SET json=json_set(json,'$.task',json(?1)) WHERE id=1",
            [&raw],
        )
        .unwrap();
    };
    update("Original");
    let queue = crate::ordinary_profile::SavedExecReview::retained_queue(
        profile.clone(),
        project,
        &task,
        until(),
    )
    .unwrap();
    assert!(!queue.editable_task);
    let labels=queue.retained_attachment_text(profile.clone(),project,&task,"saved",7,until()).unwrap();
    assert_eq!(labels.0,vec!["missing/never-opened.txt"]);
    assert_eq!(labels.1.len(),1);
    assert!(labels.1[0].contains("https://example.invalid/review?private=1"));
    assert!(labels.1[0].contains("Review this."));
    assert!(queue.retained_attachment_text(profile.clone(),project,&task,"saved",8,until()).is_err());
    assert!(queue.retained_attachment_text(profile.clone(),project,&task,"other",7,until()).is_err());
    let read = |item: Option<&str>, original| {
        queue.preview_screenshot(profile.clone(), project, &task, item, 0, original, until())
    };
    assert_eq!(read(Some("saved"), false).unwrap().0.dimensions(), (8, 6));
    assert!(read(Some("other"), false).is_err());
    assert!(read(None, false).is_err());
    assert!(read(Some("saved"), true).is_err());
    std::fs::write(&file, vec![0; png.len()]).unwrap();
    assert!(read(Some("saved"), false).is_err());
    std::fs::write(&file, &png).unwrap();
    update("Changed");
    assert!(read(Some("saved"), false).is_err());
    assert!(queue.retained_attachment_text(profile.clone(),project,&task,"saved",7,until()).is_err());
}
