#[test]
fn retained_rich_queued_followup_preserves_original_media_and_recovery() {
    use super::super::closed_code_composer::{OrdinaryMspReview, OrdinaryMspSession, OrdinarySavedNavigation as Nav};
    use crate::process::{with_inert_interactive_guarded, InteractiveMspEvent, InteractiveMspSession, InteractiveReadStatus};
    use std::time::{Duration, Instant};
    fn until() -> Instant { Instant::now() + Duration::from_secs(12) }
    fn owner<T>(profile:&Arc<OrdinaryProfile>, project:&str, task:&str, mode:&str,
        exercise:impl FnOnce(&InteractiveMspSession, OrdinaryMspSession)->T) -> T {
        let admission = OrdinaryMspReview::load(profile.clone(),project,task,until()).unwrap().prepare(until()).unwrap();
        admission.claim_opening().unwrap();
        let opening=admission.opening_fence();let confirmed=admission.confirmed_fence();let command=admission.command_id().to_owned();
        with_inert_interactive_guarded(project,task,mode,&command,
            move |starting,session,deadline| session==Some("owned-parent") && if starting {opening(deadline).is_ok()} else {confirmed("owned-parent",deadline)},
            |peer| exercise(peer,admission.confirm(peer.opened(),until()).unwrap()))
    }
    for (expected,variant) in [("accepted","typed"),("unknown","typed"),("accepted","annotations"),("accepted","whitespace"),("accepted","image-only")] {
        let fixture=Fixture::new();
        let profile=Arc::new(fixture.create("primary-turn-media").unwrap());
        let roots=OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data,projects)=roots.work_rehome_paths().unwrap();
        let run=|script:&str,action:&str,ids:&[&str]| {
            let out=std::process::Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .arg(format!("test/fixtures/{script}.mjs")).args([action,&data,&projects]).args(ids).output().unwrap();
            assert!(out.status.success(),"{script} {action}: {}",String::from_utf8_lossy(&out.stderr));
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
        };
        let seed=run("native-cold-navigation","seed",&[]);
        let project=seed["projects"][1].as_str().unwrap();
        let task=Nav::create_disconnected_muse(profile.clone(),project,seed["chats"][3].as_str(),"Rich queue",until()).unwrap();
        run("native-cold-msp-followup","seed",&[&task,"","owned-primary-turn"]);
        let original=run("native-cold-rich-queued-followup","seed",&[&task,"",variant]);
        let mode=if variant=="image-only" {"primary-turn-media-image-only"} else {"primary-turn-media"};
        let prompt=owner(&profile,project,&task,mode,|peer,mut saved| {
            let queue=saved.review_primary_queue_add(peer,until()).unwrap();
            assert_eq!(queue.text(),original["raw"].as_str().unwrap());
            assert_eq!(queue.submission_text(),original["submission"].as_str().unwrap());
            saved.enqueue_primary_draft(peer,queue,until()).unwrap();
            if expected=="accepted" && variant=="typed" {
                let image=Path::new(original["sourcePath"].as_str().unwrap());
                let clean=std::fs::read(image).unwrap();
                let mut corrupt=clean.clone();
                let end=corrupt.len()-1;corrupt[end]^=1;
                std::fs::write(image,&corrupt).unwrap();
                assert!(saved.review_primary_queue_turn(peer,until()).is_err());
                std::fs::write(image,&clean).unwrap();
                let note=Path::new(saved.workspace_root()).join("note.md");
                let clean=std::fs::read(&note).unwrap();
                std::fs::write(&note,b"Changed after enqueue.\n").unwrap();
                assert!(saved.review_primary_queue_turn(peer,until()).is_err());
                std::fs::write(&note,&clean).unwrap();
            }
            let turn=saved.review_primary_queue_turn(peer,until()).unwrap();
            let pending=saved.begin_primary_queue_turn(peer,turn,until()).unwrap();
            assert_eq!(pending.wire_text(),original["prompt"].as_str().unwrap());
            let prompt=pending.prompt_id().to_owned();
            if expected=="unknown" {return prompt;}
            assert_eq!(saved.dispatch_primary_turn(peer,&pending,until()).unwrap(),InteractiveReadStatus::Accepted);
            peer.models(until()).unwrap();
            let end=until();
            loop {
                assert!(Instant::now()<end,"Missing rich queued terminal");
                match peer.try_event() {
                    Some(InteractiveMspEvent::Turn(update))=>{
                        let terminal=update.status()=="completed";
                        saved.apply_primary_update(peer,&pending,&update,until()).unwrap();
                        if terminal {break;}
                    }
                    Some(InteractiveMspEvent::Closed(_))=>panic!("Peer closed early"),
                    _=>std::thread::sleep(Duration::from_millis(10)),
                }
            }
            assert!(saved.dispatch_primary_turn(peer,&pending,until()).is_err());
            prompt
        });
        if expected=="unknown" { owner(&profile,project,&task,mode,|peer,_|{assert!(peer.close(until()).unwrap().cleanup_confirmed);}); }
        run("native-cold-rich-queued-followup",expected,&[&task,&prompt,variant]);
    }
}
