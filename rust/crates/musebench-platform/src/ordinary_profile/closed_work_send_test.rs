#[test]
fn original_work_private_controller_runs_stops_and_reopens_the_selected_task() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use crate::{
        process::{OrdinaryWorker, SavedTurnProgress},
        windows_services::VerifiedMuseExecutable,
    };
    use serde_json::Value;
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-legacy").unwrap());
    let path = fixture.root.join("cold-legacy");
    let main = path.join("source-data/musebench.sqlite");
    let before = std::fs::read(&main).ok();
    let run = |mode: &str| {
        let output = std::process::Command::new("node")
            .arg(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../test/fixtures/native-work-cold-legacy.mjs"),
            )
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let mut work = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    let oracle = run("runtime-seed");
    let id = oracle["id"].as_str().unwrap();
    let until = || Instant::now() + Duration::from_secs(12);
    work.list("", None, None).unwrap();
    let issued = work.legacy_sources(id).unwrap();
    assert!(!issued.active);
    let selected = work
        .select_legacy_request(&issued, until())
        .expect("select original Work task");
    assert!(selected.active);
    assert!(work
        .prepare_legacy_prompt(&issued, "old selection")
        .is_err());
    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        for (index, text) in [
            "Update the private Work fixture Ω.",
            "Stop this private Work fixture Ω.",
        ]
        .into_iter()
        .enumerate()
        {
            let selected = work.legacy_sources(id).unwrap();
            let review = work.prepare_legacy_prompt(&selected, text).unwrap();
            assert_eq!(review.prompt(), oracle["prompts"][index].as_str().unwrap());
            let cancel = AtomicBool::new(false);
            let result = OrdinaryWorker::run_legacy_work(
                &mut work,
                &review,
                image.clone(),
                selection,
                &cancel,
                |step| {
                    if index == 1 && matches!(step, SavedTurnProgress::Accepted) {
                        cancel.store(true, Ordering::Release);
                    }
                },
            )
            .expect("original Work restricted process");
            assert_eq!(
                result.result,
                if index == 0 { "completed" } else { "cancelled" }
            );
            assert_eq!(result.acceptance, "accepted");
            assert!(result.cleanup_confirmed);
            let refreshed = work
                .refresh_legacy_item(id, index == 0)
                .expect("validated current Work artifact");
            assert!(refreshed.warning.is_none());
            if index == 0 {
                assert_eq!(
                    refreshed.artifact.unwrap().title(),
                    "Fixture updated by restricted Work"
                );
            }
            let saved = work
                .latest_legacy_run(id, until())
                .expect("original Work receipt")
                .unwrap();
            assert_eq!(saved.prompt_id, result.prompt_id);
            assert!(work.verify_legacy_prompt(&review).is_err());
        }
    });
    drop(work);
    assert_eq!(run("runtime-verify")["accepted"], 2);
    assert_eq!(
        std::fs::read(main).ok(),
        before,
        "main Code controller changed"
    );
}
