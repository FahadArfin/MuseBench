include!("closed_schedule_wake_test.rs");

#[test]
fn scheduled_background_chat_preserves_selection_and_original_history() {
    use crate::ordinary_profile::{OrdinarySavedNavigation as Nav, OrdinarySavedSchedules};
    use crate::windows_services::VerifiedMuseExecutable;
    use musebench_core::schedules_protocol::{RunOptions, ScheduleSpec};
    use serde_json::Value;
    use std::{
        process::Command,
        time::{Duration, Instant},
    };

    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let fixture = schedule_fixture();
        let profile = Arc::new(fixture.create("schedule-background").unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let until = || Instant::now() + Duration::from_secs(12);
        let run = |helper: &str, action: &str, args: &[&str]| -> Value {
            let out = Command::new("node")
                .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .env("CARGO_TARGET_DIR", schedule_target())
                .arg(format!("test/fixtures/{helper}.mjs"))
                .args([action, &data, &projects])
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{helper} {action}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            serde_json::from_slice(&out.stdout).unwrap()
        };
        let ids = run("native-cold-navigation", "seed", &[]);
        let project = ids["projects"][1].as_str().unwrap();
        let selected = Nav::create_disconnected_muse(
            profile.clone(),
            project,
            ids["chats"][3].as_str(),
            "Pending selected chat",
            until(),
        )
        .unwrap();
        run("native-cold-exec-turn", "seed", &[&selected]);
        let seed = run("native-scheduled-background", "seed", &[&selected]);
        let open = || {
            OrdinarySavedSchedules::open(profile.clone(), project, Some(&selected), until())
                .unwrap()
        };
        let mut spec = ScheduleSpec {
            title: "First schedule title".into(),
            project_id: project.into(),
            prompt: "Review this local note Ω.".into(),
            start_at: seed["startAt"].as_str().unwrap().into(),
            interval_minutes: 60,
            max_runs: 1,
            run_options: RunOptions {
                reasoning: "medium".into(),
                approval: "ask".into(),
                budget: "standard".into(),
                model: None,
            },
            full_access: false,
        };
        let old = open();
        old.save(None, &spec, until()).unwrap();
        assert!(
            old.save(None, &spec, until()).is_err(),
            "old snapshots cannot write again"
        );
        let editing = open();
        assert_eq!(editing.rows().len(), 1);
        spec.title = "Synthetic scheduled Chat".into();
        editing.save(Some(0), &spec, until()).unwrap();
        assert!(
            editing.save(Some(0), &spec, until()).is_err(),
            "edited snapshot must become stale"
        );
        let ready = Arc::new(open());
        assert_eq!(ready.rows()[0].title, "Synthetic scheduled Chat");
        assert!(!ready.rows()[0].enabled);
        let first = ready.arm(0, image.clone(), selection, until()).unwrap();
        first.pause().unwrap();
        assert!(!first.running());
        drop(first);
        let cold_paused = run("native-scheduled-background", "verify-paused", &[&selected]);
        assert_eq!(cold_paused["paused"], true);
        assert_eq!(cold_paused["noScheduledChild"], true);
        let paused = Arc::new(open());
        assert!(!paused.rows()[0].enabled);
        assert_eq!(paused.rows()[0].attempts, 0);
        assert!(paused.rows()[0].recent.is_empty());
        assert_eq!(paused.spec(0).unwrap().prompt, spec.prompt);
        let runtime = paused.arm(0, image, selection, until()).unwrap();
        let limit = Instant::now() + Duration::from_secs(85);
        let mut completed = false;
        while Instant::now() < limit {
            runtime.tick().unwrap();
            if !runtime.running() {
                let latest = open();
                if latest.rows()[0]
                    .recent
                    .first()
                    .is_some_and(|r| r.0 == "completed")
                {
                    completed = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        assert!(
            completed,
            "inert scheduled Chat did not settle successfully"
        );
        // A late or duplicate wake after settlement cannot admit the same occurrence.
        for _ in 0..3 {
            assert_eq!(runtime.tick().unwrap(), crate::ordinary_profile::SavedScheduleStatus::Paused);
        }
        runtime.stop();
        let verified = run("native-scheduled-background", "verify", &[&selected]);
        assert_eq!(verified["verified"], true);
        assert_eq!(verified["exactlyOneChildAndReceipt"], true);
        // Synthetic crash images derive only from the just-completed inert run.
        // First review an active original occurrence; then cover a prior
        // original restart that has already moved it into uncertain history.
        run("native-scheduled-background", "seed", &[&selected]);
        run("native-scheduled-background", "interrupt", &[]);
        let interrupted = open();
        assert!(interrupted.rows()[0].interrupted);
        interrupted
            .change(
                0,
                crate::ordinary_profile::SavedScheduleChange::ReviewInterruption,
                until(),
            )
            .unwrap();
        assert_eq!(
            run("native-scheduled-background", "verify-recovery", &[])["verified"],
            true
        );
        let history = open();
        assert!(history.history(0, until()).unwrap().outcomes[0].has_chat);
        assert!(history.chat(0, 0, None, until()).is_ok());
        run("native-scheduled-background", "history-interrupt", &[]);
        let pending = open().history(0, until()).unwrap();
        assert_eq!(pending.outcomes[0].pending_receipt, Some(true));
        assert!(pending.outcomes[0].chat_id.is_some());
        assert!(pending.outcomes[0].occurrence.is_some());
        open().recover_uncertain_chat(0, 0, until()).unwrap();
        let reopened = open().history(0, until()).unwrap();
        assert_eq!(reopened.outcomes[0].pending_receipt, Some(false));
        assert_eq!(reopened.outcomes[0].occurrence, pending.outcomes[0].occurrence);
        assert_eq!(reopened.outcomes[0].chat_id, pending.outcomes[0].chat_id);
        assert_eq!(
            run("native-scheduled-background", "verify-recovery", &[])["verified"],
            true
        );
        run("native-scheduled-background", "foreign-interrupt", &[]);
        assert_eq!(open().history(0, until()).unwrap().outcomes[0].pending_receipt, None);
        assert!(open().recover_uncertain_chat(0, 0, until()).is_err());
        assert_eq!(
            run("native-scheduled-background", "verify-foreign", &[])["untouched"],
            true
        );
    });
}
