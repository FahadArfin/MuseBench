#[test]
fn native_billing_retained_primary_proves_account_before_original_turn(){
    retained_primary_scenarios(&[("billing-account-primary","settled")]);
}
#[test]
fn retained_primary_dispatch_persists_only_the_verified_turn_and_original_changes() {
    retained_primary_scenarios(&[
        ("primary-turn", "settled"),
        ("primary-turn-media", "settled"),
        ("primary-turn-lost", "unknown"),
        ("primary-turn-report", "settled"),
        ("primary-turn-late-report","report-settled"),
        ("primary-turn-partial-lost", "partial-unknown"),
        ("primary-turn", "orphan-dispatched"),
        ("primary-turn", "orphan-accepted"),
    ]);
}

#[test]
fn retained_composer_sends_annotations_without_typed_text_and_recovers_the_exact_draft() {
    retained_primary_scenarios(&[("primary-media-fallback", "settled"), ("primary-media-fallback", "orphan-dispatched")]);
}

#[test]
fn retained_model_preference_and_verified_wire_switch_match_original(){
    retained_primary_scenarios(&[("primary-switch-model","settled"),("primary-switch-model-lost","rejected")]);
}
#[test]
fn retained_tool_activity_is_redacted_paged_and_reopened_by_the_original(){
    retained_primary_scenarios(&[("primary-tool-activity","settled")]);
}
fn retained_primary_scenarios(cases:&[(&str,&str)]){
    use super::super::closed_code_composer::{
        OrdinaryMspReview, OrdinaryMspSession, OrdinarySavedNavigation as Nav,
    };
    use crate::process::{
        with_inert_interactive_guarded, InteractiveMspEvent, InteractiveMspSession,
        InteractiveReadStatus,
    };
    use std::time::{Duration, Instant};

    fn until() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }
    const TURN: &str = "owned-primary-turn";
    fn owner<T>(
        profile: &Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        mode: &str,
        exercise: impl FnOnce(&InteractiveMspSession, OrdinaryMspSession) -> T,
    ) -> T {
        let admission = OrdinaryMspReview::load(profile.clone(), project, task, until())
            .unwrap()
            .prepare(until())
            .unwrap();
        admission.claim_opening().unwrap();
        let opening = admission.opening_fence();
        let confirmed = admission.confirmed_fence();
        let command = admission.command_id().to_owned();
        with_inert_interactive_guarded(
            project,
            task,
            mode,
            &command,
            move |starting, session, deadline| {
                session == Some("owned-parent")
                    && if starting {
                        opening(deadline).is_ok()
                    } else {
                        confirmed("owned-parent", deadline)
                    }
            },
            |peer| exercise(peer, admission.confirm(peer.opened(), until()).unwrap()),
        )
    }
    for &(fixture_name,terminal) in cases {
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create(fixture_name).unwrap());
        let mode = if fixture_name == "primary-media-fallback" { "primary-turn-media" } else { fixture_name };
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let js = |script: &str, action: &str, ids: &[&str]| {
            let result = std::process::Command::new("node")
                .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .arg(format!("test/fixtures/{script}.mjs"))
                .args([action, &data, &projects])
                .args(ids)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{script} {action}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
        };
        let start = js("native-cold-navigation", "seed", &[]);
        let project = start["projects"][1].as_str().unwrap();
        let task = Nav::create_disconnected_muse(
            profile.clone(),
            project,
            start["chats"][3].as_str(),
            "Native follow-up",
            until(),
        )
        .unwrap();
        let oracle = |action: &str, prompt: &str| {
            js("native-cold-msp-followup", action, &[&task, prompt, TURN])
        };
        let original = oracle("seed", "");
        let prompt = owner(&profile, project, &task, mode, |peer, mut saved| {
            let switching=mode.starts_with("primary-switch-model");
            if switching {
                let choices=saved.review_primary_model_options(peer,until()).unwrap();
                assert!(saved.save_primary_model_options(peer,&choices,"absent-model","medium",until()).is_err());
                assert!(saved.save_primary_model_options(peer,&choices,"fixture-alternate","unsupported",until()).is_err());
                oracle("unchanged","");
                let next=saved.save_primary_model_options(peer,&choices,"fixture-alternate","medium",until()).unwrap();
                assert_eq!(next.model(),Some("fixture-alternate"));
                assert_eq!(next.reasoning(),"medium");
                assert!(saved.save_primary_model_options(peer,&choices,"fixture","high",until()).is_err());
                oracle("preference","");
                if mode == "primary-switch-model" {
                    let initial = saved.review_primary_draft(peer, until()).unwrap();
                    let page = saved.primary_file_page(peer, &initial, "note", 0, until()).unwrap();
                    let index = page.rows().iter().position(|row| row.path == "note.md").unwrap();
                    let row = page.rows()[index].clone();
                    assert_eq!(row.hash, original["noteHash"].as_str().unwrap());
                    oracle("invalidate", "");
                    assert!(saved.attach_primary_file(peer, &page, index, until()).is_err());
                    oracle("restore", "");
                    let added = saved.attach_primary_file(peer, &page, index, until()).unwrap();
                    assert_eq!(added.selected_files().unwrap(), [row.clone()]);
                    oracle("attached-context", "");
                    assert!(saved.remove_primary_file(peer, &initial, 0, &row, until()).is_err());
                    let empty = saved.remove_primary_file(peer, &added, 0, &row, until()).unwrap();
                    assert!(empty.selected_files().unwrap().is_empty());
                    oracle("removed-context", "");
                }
            }
            if fixture_name == "primary-turn-media" {
                let before=saved.review_primary_draft(peer,until()).unwrap();
                let chosen=||std::fs::File::open(original["extraPath"].as_str().unwrap()).unwrap();
                assert!(saved.attach_primary_image(peer,&before,chosen(),"Added image.png",||false,until()).is_err());
                oracle("unchanged","");
                let added=saved.attach_primary_image(peer,&before,chosen(),"Added image.png",||true,until()).unwrap();
                assert_eq!(added.image_names().collect::<Vec<_>>(),["Reviewed page.png","Added image.png"]);
                assert_eq!(added.annotation_count(),1);
                oracle("attached-media","");
                let id=added.image_ids().nth(1).unwrap().to_owned();
                assert!(saved.remove_primary_image(peer,&before,1,&id,until()).is_err());
                let removed=saved.remove_primary_image(peer,&added,1,&id,until()).unwrap();
                assert_eq!(removed.image_names().collect::<Vec<_>>(),["Reviewed page.png"]);
                oracle("removed-media","");
                oracle("corrupt-media", "");
                assert!(saved.review_primary_turn(peer, until()).is_err());
                oracle("restore-media", "");
                oracle("unchanged", "");
            }
            if mode == "primary-turn" && terminal == "settled" {
                assert!(peer
                    .review_start(Some("unavailable-model"), "high", until())
                    .is_err());
                assert!(peer
                    .review_start(Some("fixture"), "unsupported", until())
                    .is_err());
                let stale = saved.review_primary_turn(peer, until()).unwrap();
                oracle("invalidate", "");
                assert!(saved.begin_primary_turn(peer, stale, until()).is_err());
                oracle("restore", "");
                oracle("unchanged", "");
            }
            let review = saved.review_primary_turn(peer, until()).unwrap();
            assert_eq!(
                review.context()["receipt"]["promptHash"],
                original["promptHash"]
            );
            assert_eq!(
                review.context()["receipt"]["revision"],
                original["revision"]
            );
            assert_eq!(review.text(), original["userText"].as_str().unwrap());
            assert_eq!(review.draft_text(), original["draftText"].as_str().unwrap());
            assert_eq!(review.model(),if switching{"fixture-alternate"}else{"fixture"});
            assert_eq!(review.reasoning(),if switching{"medium"}else{"high"});
            let pending = saved.begin_primary_turn(peer, review, until()).unwrap();
            let prompt = pending.prompt_id().to_owned();
            assert_eq!(pending.wire_text(), original["prompt"].as_str().unwrap());
            oracle("dispatched", &prompt);
            // Release the exact process/owner at the requested durable boundary. A new
            // peer opens this profile below, with no access to this dispatch token.
            if terminal == "orphan-dispatched" {
                return prompt;
            }
            let status = saved
                .dispatch_primary_turn(peer, &pending, until())
                .unwrap();
            if mode == "primary-switch-model-lost" {
                assert_eq!(status,InteractiveReadStatus::Rejected,"Turn was never written after the model-setting ack was lost");
            } else if mode == "primary-turn-lost" {
                assert_eq!(status, InteractiveReadStatus::Unconfirmed);
            } else {
                assert_eq!(status, InteractiveReadStatus::Accepted);
                oracle("running", &prompt);
                if terminal == "orphan-accepted" {
                    return prompt;
                }
                if terminal == "partial-unknown" {
                    peer.models(until()).unwrap();
                    let end = until();
                    let mut observed = false;
                    loop {
                        assert!(
                            Instant::now() < end,
                            "Missing observed partial or confirmed peer loss"
                        );
                        match peer.try_event() {
                            Some(InteractiveMspEvent::Turn(update)) => {
                                saved
                                    .apply_primary_update(peer, &pending, &update, until())
                                    .unwrap();
                                if update.status() == "unknown" {
                                    assert!(observed);
                                    break;
                                }
                                if !observed
                                    && update.assistant_items().any(|(id, text)| {
                                        id == "owned-partial-item" && text == "Verified partial Ω."
                                    })
                                {
                                    oracle("partial", &prompt);
                                    observed = true;
                                    // Deliberately closes the one previously acknowledged peer before its terminal event.
                                    let _ = peer.models(until());
                                }
                            }
                            Some(InteractiveMspEvent::Closed(closed)) => {
                                assert!(observed && closed.cleanup_confirmed);
                                saved
                                    .close_unconfirmed_primary(peer, &pending, until())
                                    .unwrap();
                                break;
                            }
                            Some(_) => {}
                            None => std::thread::sleep(Duration::from_millis(10)),
                        }
                    }
                    assert!(saved
                        .dispatch_primary_turn(peer, &pending, until())
                        .is_err());
                    return prompt;
                }
                if mode=="primary-turn" {
                    let end=until();
                    loop {
                        assert!(Instant::now()<end,"Missing owned native retry notice");
                        match peer.try_event(){
                            Some(InteractiveMspEvent::NativeRetry(retry))=>{
                                assert!(retry.is_current(peer,saved.owned_active_turn_id()));
                                assert!(!retry.is_current(peer,Some("another-root")));
                                assert_eq!(retry.text().as_deref(),Some("Muse scheduled a model retry · attempt 2 of 3 · scheduled delay 1,500 ms. Remaining delay unknown."));
                                break;
                            }
                            Some(InteractiveMspEvent::Turn(e))=>{saved.apply_primary_update(peer,&pending,&e,until()).unwrap();}
                            _=>std::thread::sleep(Duration::from_millis(5)),
                        }
                    }
                }
                oracle("change-note", &prompt);
                // The fixed peer releases the actual terminal event on this explicit read.
                peer.models(until()).unwrap();
                if mode=="primary-tool-activity"{
                    let end=until();
                    loop{
                        assert!(Instant::now()<end,"Missing genuine working tool observation");
                        if let Some(InteractiveMspEvent::Turn(update))=peer.try_event(){
                            let has_wait=update.tool_rows().any(|row|row["id"]=="waiting-tool"&&row["status"]=="waiting");
                            saved.apply_primary_update(peer,&pending,&update,until()).unwrap();
                            if has_wait{break;}
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    oracle("tools-running",&prompt);
                    let active_page=roots.saved_tool_activity(project,&task,0,None,until()).unwrap().unwrap();
                    assert_eq!(active_page["rows"].as_array().unwrap().len(),8);
                    let last=roots.saved_tool_activity(project,&task,8,active_page["revision"].as_str(),until()).unwrap().unwrap();
                    assert_eq!(last["rows"][1]["status"],"waiting");
                    peer.models(until()).unwrap();
                }
                if mode=="primary-turn-late-report" {
                    for phase in ["root-settled","report-running"] {
                        let end=until();
                        loop {
                            assert!(Instant::now()<end,"Missing {phase} for previously completed parent");
                            if let Some(InteractiveMspEvent::Turn(update))=peer.try_event() {
                                let target=if phase=="root-settled" {update.status()=="completed" && update.may_report_late()}
                                    else {update.status()=="running" && update.follows_completed_turn() && update.foreground_turn_id()==Some("owned-child-report")};
                                saved.apply_primary_update(peer,&pending,&update,until()).unwrap();
                                if target {break;}
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        oracle(phase,&prompt);
                        peer.models(until()).unwrap();
                    }
                }
                if mode == "primary-turn-report" {
                    let end = until();
                    loop {
                        assert!(Instant::now() < end, "Missing child result");
                        if peer
                            .reviewed_child("owned-reporting-child", 2, end)
                            .is_ok_and(|child| {
                                child.target().control_status.as_deref() == Some("resultReady")
                            })
                        {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    assert!(peer
                        .pending_requests(until())
                        .unwrap()
                        .active_turn_id
                        .is_none());
                    assert!(peer.review_start(Some("fixture"), "high", until()).is_err());
                    peer.models(until()).unwrap();
                    let end = until();
                    loop {
                        assert!(Instant::now() < end, "Missing reporting foreground");
                        if peer.pending_requests(end).unwrap().foreground_for(TURN)
                            == Some("owned-child-report")
                        {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    assert_eq!(
                        saved.review_steering(peer, until()).unwrap().turn_id,
                        "owned-child-report"
                    );
                    peer.inventory(until()).unwrap();
                    let end = until();
                    let request = loop {
                        assert!(
                            Instant::now() < end,
                            "Missing authenticated reporting approval"
                        );
                        if let Some(r) = peer
                            .pending_requests(end)
                            .unwrap()
                            .requests
                            .into_iter()
                            .find(|r| r.request_id() == "approval-one")
                        {
                            break r;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    };
                    assert_eq!(request.root_turn_id(), Some(TURN));
                    assert_eq!(request.turn_id(), "owned-child-report");
                    let denial = saved
                        .hold_pending_response(
                            peer,
                            &request,
                            crate::process::PendingResponseAction::Choice {
                                choice_id: "deny".into(),
                            },
                            until(),
                        )
                        .unwrap();
                    let response = peer.respond_admitted(&denial, until()).unwrap();
                    saved
                        .finish_pending_response(&denial, &response, until())
                        .unwrap();
                    assert_eq!(response.outcome(), Some("denied"));
                    peer.models(until()).unwrap();
                }
                let end = until();
                let mut retry_cleared=mode!="primary-turn";
                let mut completed=false;
                while !completed || !retry_cleared {
                    assert!(
                        Instant::now() < end,
                        "Missing matched primary terminal frame"
                    );
                    match peer.try_event() {
                        Some(InteractiveMspEvent::Turn(update)) => {
                            let terminal = update.status() == "completed";
                            if terminal {
                                assert_eq!(update.turn_id(), Some(TURN));
                                if mode.ends_with("-report") {
                                    assert_eq!(
                                        update.foreground_turn_id(),
                                        Some("owned-child-report")
                                    );
                                }
                                let expected_answer=if mode=="primary-turn-media" {
                                    format!("Retained follow-up complete Ω. {}", original["promptHash"].as_str().unwrap())
                                }else{"Retained follow-up complete Ω.".to_owned()};
                                assert_eq!(update.assistant_text(),expected_answer);
                            }
                            saved
                                .apply_primary_update(peer, &pending, &update, until())
                                .unwrap();
                            if terminal {completed=true;}
                        }
                        Some(InteractiveMspEvent::NativeRetry(retry))=>{
                            assert!(retry.is_current(peer,Some(TURN)));
                            retry_cleared=retry.text().is_none();
                        }
                        Some(InteractiveMspEvent::Closed(event)) => {
                            panic!("Peer closed early: {event:?}")
                        }
                        Some(_) => {}
                        None => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
            }
            assert!(
                saved
                    .dispatch_primary_turn(peer, &pending, until())
                    .is_err(),
                "Consumed ticket replayed"
            );
            assert!(peer.close(until()).unwrap().cleanup_confirmed);
            prompt
        });
        if terminal.starts_with("orphan-") {
            oracle(
                if terminal == "orphan-accepted" {
                    "running"
                } else {
                    "dispatched"
                },
                &prompt,
            );
            owner(&profile, project, &task, "primary-turn", |peer, saved| {
                assert!(
                    saved.review_primary_turn(peer, until()).is_err(),
                    "Unknown confirmation requires explicit recovery"
                );
                assert!(peer.close(until()).unwrap().cleanup_confirmed);
            });
            oracle("unknown", &prompt);
        } else {
            oracle(terminal, &prompt);
            if mode=="primary-tool-activity"{
                let page=roots.saved_tool_activity(project,&task,0,None,until()).unwrap().unwrap();
                assert_eq!(page["rows"].as_array().unwrap().len(),8);
                assert_eq!(page["rows"][0]["subject"],"notes/  Ω.md");assert_eq!(page["rows"][0]["truncated"],true);assert_eq!(page["more"],true);
                let more=roots.saved_tool_activity(project,&task,8,page["revision"].as_str(),until()).unwrap().unwrap();
                assert_eq!(more["rows"][1]["id"],"waiting-tool");assert_eq!(more["rows"][1]["status"],"interrupted");assert_eq!(more["more"],false);
                assert!(matches!(roots.saved_tool_activity_status(project,&task,8,Some("old"),until()), Ok(Some(None))));
                assert!(roots.saved_tool_activity(project,&task,8,Some("old"),until()).is_err());
                assert!(matches!(roots.saved_tool_activity_status(project,&task,8,page["revision"].as_str(),until()), Ok(Some(Some(_)))));
            }
        }
    }
}
