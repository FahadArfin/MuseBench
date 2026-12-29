#[test]
fn saved_restricted_turn_matches_original_context_and_reopens_original_execution_history() {
    use super::super::closed_code_composer::{
        ColdComposerError, OrdinarySavedNavigation as Nav, SavedExecReview,
    };
    use crate::process::RestrictedTurnOutcome;
    use musebench_core::exec_events::{RestrictedMode, RestrictedTurnFold};
    use serde_json::{Value, json};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-exec").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(7);
    let run = |helper: &str, action: &str, args: &[&str]| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                format!("test/fixtures/{helper}.mjs"),
                action.to_owned(),
                data.clone(),
                projects.clone(),
            ])
            .args(args)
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
    let p = ids["projects"][1].as_str().unwrap();
    let t = Nav::create_disconnected_muse(
        profile.clone(),
        p,
        ids["chats"][3].as_str(),
        "Saved restricted model chat",
        until(),
    )
    .unwrap();
    let seed: Value = serde_json::from_slice(&run("native-cold-exec-turn", "seed", &[&t])).unwrap();
    let seeded: Value = serde_json::from_slice(&run("native-cold-exec-turn", "seed-retention", &[&t])).unwrap();
    assert_eq!(seeded["runs"], 40);
    assert_eq!(seeded["captures"], 20);
    use crate::ordinary_profile::{SavedOfflineRecentContext, SavedRecentContextChange};
    {
        let mut excerpts = SavedOfflineRecentContext::open(profile.clone(), p, &t, until()).unwrap();
        assert!(!excerpts.has_saved_session());
        excerpts.change(SavedRecentContextChange::AutoPrepare(true), until()).unwrap();
    }
    let review = || SavedExecReview::load(profile.clone(), p, &t, until());
    let stale = review().unwrap();
    let first = review().unwrap();
    assert_eq!(
        first.input().prompt,
        seed["expectedPrompt"].as_str().unwrap()
    );
    assert_eq!(first.input().draft_text, seed["draft"].as_str().unwrap());
    let binary = std::env::current_exe().unwrap();
    let binary = binary.to_str().unwrap();
    let mut admission = first.prepare(binary, Some("1.4.14"), until()).unwrap();
    assert!(matches!(
        stale.prepare(binary, Some("1.4.14"), until()),
        Err(ColdComposerError::Stale) | Err(ColdComposerError::Unsupported)
    ));
    assert!(review().is_err());
    let fence = admission.runtime_fence();
    assert!(fence());
    assert!(Nav::create_disconnected_muse(profile.clone(),p,Some(&t),"Cannot leave a running fixture",until()).is_err());
    admission.assert_current(until()).unwrap();
    let id = admission.prompt_id().to_owned();
    admission.mark_dispatched(until()).unwrap();
    assert_eq!(
        admission.mark_dispatched(until()),
        Err(ColdComposerError::Stale)
    );
    let mut fold = RestrictedTurnFold::new(RestrictedMode::ChatNoShell, None);
    let mut counts = [0usize; 2];

    let captured = include_str!("../../../../../test/fixtures/native-mcp-startup.jsonl");
    for line in captured.lines() {
        let mut row: Value = serde_json::from_str(line).unwrap();
        let event = row["payload_type"].as_str().unwrap();
        if !matches!(
            event,
            "runtime.command.accepted"
                | "session.run.linked"
                | "run.model.configured"
                | "turn.input.user"
                | "run.lifecycle.started"
                | "run.output.delta"
                | "run.usage"
                | "run.terminal.completed"
        ) {
            continue;
        }
        let stream = usize::from(row["stream"]["kind"] != "session");
        counts[stream] += 1;
        row["sequence"] = json!(counts[stream]);
        fold.accept(row.to_string().as_bytes()).unwrap();
        admission.observe(&fold, until()).unwrap();
    }
    let output = fold.received_text().to_owned();
    assert!(!output.is_empty());
    assert!(fence());
    let status = admission
        .finish(
            fold,
            &RestrictedTurnOutcome {
                dispatched: true,
                exit_code: Some(0),
                fault: None,
                cleanup_confirmed: true,
            },
            until(),
        )
        .unwrap();
    assert_eq!(status.result, "completed");
    assert_eq!(status.acceptance, "accepted");
    assert!(!fence());
    let readback: Value =
        serde_json::from_slice(&run("native-cold-exec-turn", "verify", &[&t, &id, &output]))
            .unwrap();
    assert_eq!(readback["historyVerified"], true);
    let capacity: Value = serde_json::from_slice(&run("native-cold-exec-turn", "verify-retention", &[&t, &id])).unwrap();
    assert_eq!(capacity["oldestRunRemoved"], true);
    assert_eq!(capacity["oldestCaptureRemoved"], true);
    assert_eq!(capacity["newRunRetained"], true);
    assert_eq!(capacity["annotatedOriginalsReleased"], true);
    assert_eq!(readback["recentContext"]["autoPrepare"], true);
    assert!(readback["recentContext"]["prepared"].is_null());
    assert_eq!(readback["receipt"]["revision"], seed["revision"]);
    assert_eq!(
        readback["receipt"]["promptHash"],
        seed["summary"]["receipt"]["promptHash"]
    );
    let before=run("native-cold-settled-navigation","capture",&[&t]);
    let next=Nav::create_disconnected_muse(profile.clone(),p,Some(&t),"Next saved chat",until()).unwrap();
    assert_ne!(next,t);
    assert_eq!(Nav::select(profile.clone(),Some(p),Some(&next),p,Some(&t),until()).unwrap().as_deref(),Some(t.as_str()));
    assert_eq!(run("native-cold-settled-navigation","capture",&[&t]),before);
    let after:Value=serde_json::from_slice(&run("native-cold-exec-turn","verify",&[&t,&id,&output])).unwrap();
    assert_eq!(after["historyVerified"],true);
    assert_eq!(after["receipt"],readback["receipt"]);
    let sibling=Nav::create_disconnected_muse(profile.clone(),p,Some(&t),"Review saved file changes",until()).unwrap();
    run("native-cold-settled-navigation","edit-source",&[&sibling]);
    assert_eq!(Nav::select(profile.clone(),Some(p),Some(&sibling),p,Some(&t),until()).unwrap().as_deref(),Some(t.as_str()));
    run("native-cold-settled-navigation","verify-changes",&[&t]);
}

#[test]
fn normal_saved_turn_runs_an_owned_inert_windows_job_and_persists_success_and_accepted_cancel() {
    use super::super::closed_code_composer::{OrdinarySavedNavigation as Nav, SavedExecReview};
    use crate::process::{SavedRestrictedConnection, SavedTurnProgress};
    use crate::windows_services::VerifiedMuseExecutable;
    use serde_json::Value;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("saved-exec-peer").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(7);
    let run = |helper: &str, action: &str, args: &[&str]| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                format!("test/fixtures/{helper}.mjs"),
                action.to_owned(),
                data.clone(),
                projects.clone(),
            ])
            .args(args)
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
    let p = ids["projects"][1].as_str().unwrap();
    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let task=Nav::create_disconnected_muse(profile.clone(),p,ids["chats"][3].as_str(),"Restricted multi-turn fixture",until()).expect("new disconnected fixture");
        let mut ready=None;
        for cancel in [false,true] {
            let seed: Value =
                serde_json::from_slice(&run("native-cold-exec-turn", if cancel{"seed"}else{"seed-refreshed"}, &[&task])).unwrap();
            if !cancel{
                crate::ordinary_profile::OrdinaryMspReview::load(profile.clone(),p,&task,until()).expect("the original refreshed project can review an idle MSP connection");
            }
            let ready=ready.get_or_insert_with(|| SavedRestrictedConnection::connect(profile.clone(),p,&task,image.clone(),selection,Instant::now()+Duration::from_secs(20)).unwrap());
            if !cancel {
                ready.reviewed_access(p,&task,until()).unwrap().verify_original_fixture();
                assert!(ready.reviewed_access(p,"another-task",until()).is_err());
            }
            image.expire_fixture_admission();
            assert!(!image.is_current_for(selection));
            let review = SavedExecReview::load(profile.clone(), p, &task, until()).unwrap();
            assert_eq!(
                review.input().prompt,
                seed["expectedPrompt"].as_str().unwrap()
            );
            let requested = AtomicBool::new(false);
            let mut events = Vec::new();
            let mut admitted_id = None;
            let mut streamed = String::new();
            let mut temporary_reader = None;
            let result =
                ready.run(review, &requested, |e| {
                    if let SavedTurnProgress::Admitted(id) = e {
                        admitted_id = Some(id.to_owned());
                    }
                    if let SavedTurnProgress::Output(suffix) = e {
                        assert_eq!(events.last().map(String::as_str), Some("Accepted"));
                        streamed.push_str(suffix);
                    } else {
                        events.push(format!("{e:?}"));
                    }
                    if matches!(e,SavedTurnProgress::Started) {
                        assert!(ready.reviewed_access(p,&task,until()).is_err(),"busy connection cannot reaffirm access");
                        if !cancel {
                            // The real handler below must wait for this finite
                            // OS read lease before publishing the accepted turn.
                            use std::os::windows::fs::OpenOptionsExt;
                            let file = std::fs::OpenOptions::new().read(true).share_mode(1)
                                .open(Path::new(&data).join("musebench.sqlite")).unwrap();
                            temporary_reader = Some(std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(350));
                                drop(file);
                            }));
                        }
                    }
                    if cancel && matches!(e, SavedTurnProgress::Accepted) {
                        requested.store(true, Ordering::Release);
                    }
                })
                .unwrap_or_else(|err| panic!("normal saved turn: {err:?}; progress {events:?}"));
            if let Some(reader) = temporary_reader { reader.join().unwrap(); }
            assert_eq!(events, ["Checking", "Admitted", "Started", "Accepted"]);
            assert_eq!(admitted_id.as_deref(), Some(result.prompt_id.as_str()));
            assert_eq!(streamed, if cancel { "" } else { "Pinned inert answer Ω." });
            assert_eq!(
                result.result,
                if cancel { "cancelled" } else { "completed" }
            );
            assert_eq!(result.acceptance, "accepted");
            assert!(result.cleanup_confirmed);
            let helper = if cancel {
                "native-cold-exec-cancelled"
            } else {
                "native-cold-exec-turn"
            };
            let check = run(
                helper,
                "verify",
                &[&task, &result.prompt_id, "Pinned inert answer Ω."],
            );
            let value: Value = serde_json::from_slice(&check).unwrap();
            assert_eq!(value["historyVerified"], true);
            eprintln!("Original controller reopened {name} from normal saved turn",name=result.result);
        }
        let ready = ready.unwrap();
        let persisted_id = ready.connection_id().to_owned();
        let verified=ready.reviewed_access(p,&task,until()).unwrap().confirm(until()).unwrap();
        assert_eq!(verified.session_id,persisted_id);
        assert!(verified.permission_verified && !verified.full_access && verified.native_session_id.is_none());
        // An independent reader can deny a receipt write after the real Job
        // starts. Never reconnect this lease or offer the draft as safe to retry.
        run("native-cold-exec-turn", "seed", &[&task]);
        let review = SavedExecReview::load(profile.clone(), p, &task, until()).unwrap();
        let early_retry = SavedExecReview::load(profile.clone(), p, &task, until()).unwrap();
        let mut reader = None;
        let result = ready.run(review, &AtomicBool::new(false), |event| {
            if matches!(event, SavedTurnProgress::Started) {
                use std::os::windows::fs::OpenOptionsExt;
                reader = Some(std::fs::OpenOptions::new().read(true).share_mode(1)
                    .open(Path::new(&data).join("musebench.sqlite")).unwrap());
            }
        });
        assert!(reader.is_some());
        assert!(matches!(result, Err(crate::process::SavedTurnError::Unconfirmed)));
        assert!(!ready.is_connected());
        drop(reader);
        ready.disconnect();
        assert!(ready.reviewed_access(p,&task,until()).is_err());
        assert!(SavedExecReview::load(profile.clone(), p, &task, until()).is_err());
        assert!(matches!(ready.run(early_retry, &AtomicBool::new(false), |_| panic!("disconnected run started")), Err(crate::process::SavedTurnError::Stale)));
    });
}
