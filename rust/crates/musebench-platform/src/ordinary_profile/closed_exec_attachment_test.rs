#[test]
fn explicit_saved_files_round_trip_original_chat_plan_and_historical_snapshots() {
    use crate::{
        ordinary_profile::{OrdinarySavedNavigation as Nav, SavedExecReview},
        process::SavedRestrictedConnection,
        windows_services::VerifiedMuseExecutable,
    };
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("saved-attachments").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(9);
    let node = |file: &str, op: &str, args: &[&str]| {
        let out = std::process::Command::new("node")
            .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{file}.mjs"))
            .args([op, &data, &projects])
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
        serde_json::from_slice(&node("native-cold-navigation", "seed", &[])).unwrap();
    let p = ids["projects"][1].as_str().unwrap();
    let t = Nav::create_disconnected_muse(
        profile.clone(),
        p,
        ids["chats"][3].as_str(),
        "Selected source files",
        until(),
    )
    .unwrap();
    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let connection = SavedRestrictedConnection::connect(
            profile.clone(),
            p,
            &t,
            image,
            selection,
            Instant::now() + Duration::from_secs(25),
        )
        .unwrap();
        for mode in ["chat", "plan"] {
            let expected: serde_json::Value =
                serde_json::from_slice(&node("native-cold-exec-files", "seed", &[&t, mode]))
                    .unwrap();
            let read = || SavedExecReview::load(profile.clone(), p, &t, until());
            let mut review = read().unwrap();
            assert_eq!(
                serde_json::to_value(&review.input().files).unwrap(),
                expected["refs"]
            );
            assert_eq!(review.input().prompt, expected["prompt"]);
            if mode == "chat" {
                let path =
                    std::path::Path::new(expected["root"].as_str().unwrap()).join("A-notes.md");
                let original = std::fs::read(&path).unwrap();
                // Exercise the actual saved-draft context assembly, not just a
                // UI predicate: captured references must match current bytes.
                let (preview, summary) = SavedExecReview::inspect_saved_context(profile.clone(), p, &t, until()).unwrap();
                assert!(preview.contains("shared original content Ω."));
                assert!(summary["receipt"]["sources"].as_array().unwrap().iter().any(|source|
                    source["path"] == "A-notes.md"));
                std::fs::write(&path, b"changed after the review").unwrap();
                assert!(SavedExecReview::inspect_saved_context(profile.clone(), p, &t, until()).is_err());
                assert!(read().is_err());
                assert!(review
                    .prepare(
                        std::env::current_exe().unwrap().to_str().unwrap(),
                        Some("1.4.14"),
                        until()
                    )
                    .is_err());
                std::fs::write(&path, b"\x00binary").unwrap();
                assert!(read().is_err());
                std::fs::write(&path, original).unwrap();
                let (restored, _) = SavedExecReview::inspect_saved_context(profile.clone(), p, &t, until()).unwrap();
                assert_eq!(restored, preview);
                review = read().unwrap();
            }
            let outcome = connection
                .run(review, &std::sync::atomic::AtomicBool::new(false), |_| {})
                .unwrap();
            assert_eq!(outcome.result, "completed");
            node(
                "native-cold-exec-files",
                "verify",
                &[&t, mode, &outcome.prompt_id],
            );
            let sources = crate::ordinary_profile::OrdinarySavedTranscript::saved_sources(
                profile.clone(),
                p,
                &t,
                until(),
            )
            .unwrap();
            assert_eq!(sources[0].message_id, outcome.prompt_id);
            assert_eq!(sources[0].path, "z-notes.md");
            assert_eq!(
                sources[0].text,
                format!("{mode} saved source 月\nsecond line 🪴")
            );
            assert_eq!(sources.len(), if mode == "plan" { 4 } else { 2 });
        }
    });
}
