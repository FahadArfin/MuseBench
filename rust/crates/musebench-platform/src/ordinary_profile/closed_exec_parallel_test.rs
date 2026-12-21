#[test]
fn two_restricted_chats_execute_across_saved_navigation_and_reopen_in_original() {
    use super::super::closed_code_composer::{
        OrdinarySavedComposer as Composer, OrdinarySavedNavigation as Nav, SavedExecReview,
    };
    use crate::process::{SavedRestrictedConnection, SavedTurnProgress};
    use crate::windows_services::VerifiedMuseExecutable;
    use serde_json::Value;
    use std::{
        process::Command,
        sync::{atomic::AtomicBool, mpsc},
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("two-saved-chats").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(12);
    let run = |helper: &str, args: &[&str]| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{helper}.mjs"))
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
    let ids: Value =
        serde_json::from_slice(&run("native-cold-navigation", &["seed", &data, &projects]))
            .unwrap();
    let pa = ids["projects"][0].as_str().unwrap();
    let pb = ids["projects"][1].as_str().unwrap();
    let b = Nav::create_disconnected_muse(
        profile.clone(),
        pb,
        ids["chats"][3].as_str(),
        "Parallel second chat",
        until(),
    )
    .unwrap();
    Nav::select(
        profile.clone(),
        Some(pb),
        Some(&b),
        pa,
        ids["chats"][1].as_str(),
        until(),
    )
    .unwrap();
    let a = Nav::create_disconnected_muse(
        profile.clone(),
        pa,
        ids["chats"][1].as_str(),
        "Parallel first chat",
        until(),
    )
    .unwrap();
    run("native-multichat-completed",&[&data,&projects,pa,&a,"seed"]);
    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let first = SavedRestrictedConnection::connect(
            profile.clone(),
            pa,
            &a,
            image.clone(),
            selection,
            until(),
        )
        .unwrap();
        let mut review = SavedExecReview::load(profile.clone(), pa, &a, until()).unwrap();
        let first_grant = review.enable_background_navigation().unwrap();
        assert!(!first_grant.is_active());
        let cancel = AtomicBool::new(false);
        let result = std::thread::scope(|scope| {
            let (notify, accepted) = mpsc::channel();
            let (release, proceed) = mpsc::channel();
            let a_job = scope.spawn(|| {
                first.run(review, &cancel, move |e| {
                    if matches!(e, SavedTurnProgress::Accepted) {
                        notify.send(()).unwrap();
                        proceed
                            .recv_timeout(Duration::from_secs(40))
                            .expect("release first owner");
                    }
                })
            });
            accepted
                .recv_timeout(Duration::from_secs(20))
                .expect("first real restricted process accepted");
            assert!(first_grant.is_active());
            let grants = std::slice::from_ref(&first_grant);
            assert!(SavedExecReview::recover_background_drafts(profile.clone(), until()).is_err());
            Nav::select_retained(
                profile.clone(),
                Some(pa),
                Some(&a),
                pa,
                Some(&a),
                grants,
                until(),
            )
            .expect("owned same-task selection");
            Nav::select_retained(
                profile.clone(),
                Some(pa),
                Some(&a),
                pb,
                Some(&b),
                grants,
                until(),
            )
            .expect("select second original project");
            let mut editor = Composer::open(profile.clone(), pb, &b, until()).unwrap();
            assert!(
                editor
                    .save_text("Unreviewed cross-chat write", "chat", until())
                    .is_err(),
                "generic writers cannot advance the active group"
            );
            editor
                .save_text_with_owners("Read second simultaneous fixture Ω.", "chat", grants, until())
                .expect("save second original draft while first is running");
            let second = SavedRestrictedConnection::connect(
                profile.clone(),
                pb,
                &b,
                image.clone(),
                selection,
                until(),
            )
            .expect("connect second selected chat after first accepted");
            let mut review = SavedExecReview::load(profile.clone(), pb, &b, until()).unwrap();
            let second_grant = review.enable_background_navigation().unwrap();
            let b_result = second
                .run(review, &cancel, |e| {
                    if matches!(e, SavedTurnProgress::Accepted) {
                        assert!(second_grant.is_active() && first_grant.is_active());
                        assert!(
                            Nav::select_retained(
                                profile.clone(),
                                Some(pb),
                                Some(&b),
                                pa,
                                Some(&a),
                                grants,
                                until()
                            )
                            .is_err(),
                            "partial owner set"
                        );
                        let both = [first_grant.clone(), second_grant.clone()];
                        Nav::select_retained(
                            profile.clone(),
                            Some(pb),
                            Some(&b),
                            pa,
                            Some(&a),
                            &both,
                            until(),
                        )
                        .expect("return to still-running original chat");
                        Nav::select_retained(
                            profile.clone(),
                            Some(pa),
                            Some(&a),
                            pb,
                            Some(&b),
                            &both,
                            until(),
                        )
                        .expect("return to foreground second task");
                    }
                })
                .expect("second independent restricted job completed");
            assert!(!second_grant.is_active());
            release.send(()).unwrap();
            (
                a_job
                    .join()
                    .unwrap()
                    .expect("background first job completed"),
                b_result,
            )
        });
        assert!(!first_grant.is_active());
        let executable=image.committed_application_path().unwrap();
        let pid=|file:&str| std::fs::read_to_string(executable.parent().unwrap().join(file)).unwrap().trim().parse::<u32>().unwrap();
        let (first_pid,second_pid)=(pid("first.pid"),pid("second.pid"));
        assert_ne!(first_pid,second_pid);
        eprintln!("Independent verified Windows fixture processes {first_pid} and {second_pid} overlapped.");
        run(
            "native-multichat-completed",
            &[
                &data,
                &projects,
                pa,
                &a,
                &result.0.prompt_id,
                pb,
                &b,
                &result.1.prompt_id,
            ],
        );
        // A durable native intent can survive process death after deselection.
        // The exclusive recovery path must settle exactly that task and leave its draft intact.
        Nav::select(profile.clone(), Some(pb), Some(&b), pa, Some(&a), until()).unwrap();
        run("native-cold-exec-turn", &["seed", &data, &projects, &a]);
        let mut review = SavedExecReview::load(profile.clone(), pa, &a, until()).unwrap();
        let grant = review.enable_background_navigation().unwrap();
        review.admit_connected_draft(&first).unwrap();
        let mut intent = review
            .prepare(
                image
                    .committed_application_path()
                    .unwrap()
                    .to_str()
                    .unwrap(),
                Some("1.4.14"),
                until(),
            )
            .unwrap();
        intent.mark_dispatched(until()).unwrap();
        let interrupted = intent.prompt_id().to_string();
        Nav::select_retained(
            profile.clone(),
            Some(pa),
            Some(&a),
            pb,
            Some(&b),
            std::slice::from_ref(&grant),
            until(),
        )
        .unwrap();
        drop(intent);
        assert!(!grant.is_active());
        assert_eq!(
            SavedExecReview::recover_background_drafts(profile.clone(), until()).unwrap(),
            1
        );
        assert_eq!(
            SavedExecReview::recover_background_drafts(profile.clone(), until()).unwrap(),
            0
        );
        let db = rusqlite::Connection::open(Path::new(&data).join("musebench.sqlite")).unwrap();
        let (selected,preserved,result):(String,String,String)=db.query_row(
            "SELECT json_extract(a.json,'$.task.id'),json_extract(d.json,'$.text'),json_extract(r.json,'$.result') FROM app a JOIN code_drafts d ON d.draft_key=? JOIN execution_receipts r ON r.id=? AND r.task_id=? WHERE a.id=1",rusqlite::params![format!("{pa}:{a}"),interrupted,a],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
        assert_eq!(
            (selected.as_str(), preserved.as_str(), result.as_str()),
            (b.as_str(), "Review this local note Ω.", "unknown")
        );
    });
}
