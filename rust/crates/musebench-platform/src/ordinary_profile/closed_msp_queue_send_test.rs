#[test]
fn retained_queued_recent_turn_accepts_once_and_preserves_unknown() {
    use super::super::closed_code_composer::{OrdinaryMspReview, OrdinaryMspSession, OrdinarySavedNavigation as Nav};
    use crate::process::{with_inert_interactive_guarded, InteractiveMspEvent, InteractiveMspSession, InteractiveReadStatus};
    use std::time::{Duration, Instant};
    fn until() -> Instant { Instant::now() + Duration::from_secs(10) }
    fn owner<T>(profile:&Arc<OrdinaryProfile>, project:&str, task:&str, mode:&str,
        exercise:impl FnOnce(&InteractiveMspSession, OrdinaryMspSession)->T) -> T {
        let admission = OrdinaryMspReview::load(profile.clone(), project, task, until()).unwrap().prepare(until()).unwrap();
        admission.claim_opening().unwrap();
        let opening = admission.opening_fence();
        let confirmed = admission.confirmed_fence();
        let command = admission.command_id().to_owned();
        with_inert_interactive_guarded(project, task, mode, &command,
            move |starting, session, deadline| session == Some("owned-parent")
                && if starting { opening(deadline).is_ok() } else { confirmed("owned-parent", deadline) },
            |peer| exercise(peer, admission.confirm(peer.opened(), until()).unwrap()))
    }
    for (mode, result) in [("primary-turn", "accepted"), ("primary-turn-lost", "unknown"), ("primary-turn", "orphan"), ("primary-turn", "accepted-orphan"), ("primary-turn", "not-sent")] {
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create("queued-followup").unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let run = |script:&str, action:&str, ids:&[&str]| {
            let out = std::process::Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .arg(format!("test/fixtures/{script}.mjs")).args([action,&data,&projects]).args(ids).output().unwrap();
            assert!(out.status.success(), "{script} {action}: {}",String::from_utf8_lossy(&out.stderr));
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
        };
        let seed = run("native-cold-navigation","seed",&[]);
        let project = seed["projects"][1].as_str().unwrap();
        let task = Nav::create_disconnected_muse(profile.clone(),project,seed["chats"][3].as_str(),"Queue follow-up",until()).unwrap();
        run("native-cold-msp-followup","seed",&[&task,"","owned-primary-turn"]);
        let oracle = run("native-cold-queued-followup","seed",&[&task,""]);
        let prompt = owner(&profile,project,&task,mode,|peer,mut saved| {
            let review = saved.review_primary_queue_turn(peer,until()).unwrap();
            assert_eq!(review.text(),"Review the saved project note Ω.");
            let pending = saved.begin_primary_queue_turn(peer,review,until()).unwrap();
            assert_eq!(pending.wire_text(),oracle["prompt"].as_str().unwrap());
            let prompt = pending.prompt_id().to_owned();
            if result == "orphan" { return prompt; }
            if result == "not-sent" {
                assert!(peer.close(until()).unwrap().cleanup_confirmed);
            }
            let admission = saved.dispatch_primary_turn(peer,&pending,until()).unwrap();
            if result == "unknown" { assert_eq!(admission,InteractiveReadStatus::Unconfirmed); }
            else if result == "not-sent" { assert_eq!(admission,InteractiveReadStatus::Rejected); }
            else {
                assert_eq!(admission,InteractiveReadStatus::Accepted);
                if result == "accepted-orphan" { return prompt; }
                peer.models(until()).unwrap();
                let end = until();
                loop {
                    assert!(Instant::now()<end,"Missing queued terminal frame");
                    match peer.try_event() {
                        Some(InteractiveMspEvent::Turn(update)) => {
                            let terminal = update.status()=="completed";
                            saved.apply_primary_update(peer,&pending,&update,until()).unwrap();
                            if terminal { break; }
                        }
                        Some(InteractiveMspEvent::Closed(_)) => panic!("Peer closed early"),
                        _ => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
            }
            assert!(saved.dispatch_primary_turn(peer,&pending,until()).is_err());
            prompt
        });
        if matches!(result, "orphan" | "accepted-orphan") {
            owner(&profile,project,&task,"primary-turn",|peer,_saved| { assert!(peer.close(until()).unwrap().cleanup_confirmed); });
        }
        run("native-cold-queued-followup",match result {"accepted"=>"accepted","accepted-orphan"=>"accepted-unknown","not-sent"=>"not-sent",_=>"unknown"},&[&task,&prompt,oracle["digest"].as_str().unwrap()]);
    }
}

#[test]
fn connected_append_lost_ack_requires_exact_fresh_postimage() {
    use super::super::closed_code_composer::{ColdComposerError, OrdinaryMspReview, OrdinarySavedNavigation as Nav};
    use crate::process::with_inert_interactive_guarded;
    use std::time::{Duration, Instant};
    fn until() -> Instant { Instant::now() + Duration::from_secs(10) }
    for mismatch in [false, true] {
        let fixture=Fixture::new();
        let profile=Arc::new(fixture.create("queue-append-proof").unwrap());
        let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data,projects)=roots.work_rehome_paths().unwrap();
        let output=std::process::Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["test/fixtures/native-cold-navigation.mjs","seed",&data,&projects]).output().unwrap();
        assert!(output.status.success());
        let seed:serde_json::Value=serde_json::from_slice(&output.stdout).unwrap();
        let project=seed["projects"][1].as_str().unwrap();
        let task=Nav::create_disconnected_muse(profile.clone(),project,seed["chats"][3].as_str(),"Append proof",until()).unwrap();
        let admission=OrdinaryMspReview::load(profile.clone(),project,&task,until()).unwrap().prepare(until()).unwrap();
        admission.claim_opening().unwrap();
        let opening=admission.opening_fence(); let confirmed=admission.confirmed_fence();
        let command=admission.command_id().to_owned();
        // This fresh disconnected chat has no retained session to resume.
        with_inert_interactive_guarded(project,&task,"start",&command,
            move |_,session,deadline| match session {
                None => opening(deadline).is_ok(),
                Some(id) => confirmed(id, deadline),
            },
            |peer| {
                let mut saved=admission.confirm(peer.opened(),until()).unwrap();
                let result=saved.fixture_append_lost_ack(peer,mismatch,until());
                if mismatch { assert!(matches!(result, Err(ColdComposerError::Unknown))); }
                else {
                    assert_eq!(result.unwrap(),1);
                    let (queue,_)=saved.primary_queue_choices(peer,until()).unwrap();
                    assert_eq!(queue.rows.len(),1);
                    assert_eq!(queue.rows[0].text,"fixture append");
                    use crate::ordinary_profile::SavedQueueChange;
                    let item = queue.rows[0].id.clone();
                    let edit = SavedQueueChange::EditPrompt {
                        item: item.clone(), mode: "plan".into(), text: "changed once".into(),
                    };
                    let (edited, _) = saved.fixture_change_lost_ack(peer, &queue, edit, false, until()).unwrap();
                    assert_eq!(edited.rows.len(), 1);
                    assert_eq!(edited.rows[0].id, item);
                    assert_eq!(edited.rows[0].revision, queue.rows[0].revision + 1);
                    assert_eq!(edited.rows[0].mode, "plan");
                    assert_eq!(saved.queue_connected_text(peer, None, "second", "chat", until()).unwrap(), 2);
                    let (before, _) = saved.primary_queue_choices(peer, until()).unwrap();
                    let action = before.move_to_position(0, 1).unwrap();
                    let (moved, _) = saved.fixture_change_lost_ack(peer, &before, action, false, until()).unwrap();
                    assert_eq!(moved.rows[0].text, "second");
                    assert_eq!(moved.rows[1].id, item);
                    assert_eq!(moved.rows[1].text, "changed once");
                    let change = SavedQueueChange::EditPrompt {
                        item, mode: "chat".into(), text: "unconfirmed".into(),
                    };
                    assert!(matches!(saved.fixture_change_lost_ack(peer, &moved, change, true, until()),
                        Err(ColdComposerError::Unknown)));
                }
                assert!(peer.close(until()).unwrap().cleanup_confirmed);
            });
    }
}
