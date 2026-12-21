#[test]
fn selected_native_fork_requires_independent_release_before_original_child_publication() {
    use super::super::closed_code_composer::{OrdinaryMspReview, OrdinarySavedNavigation};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    for mode in ["fork-ready", "fork-lost-leave", "fork-late-create"] {
        let expect_child = mode == "fork-ready";
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create("native-fork").unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let until = || Instant::now() + Duration::from_secs(12);
        let run = |helper: &str, action: &str, args: &[&str]| {
            let out = Command::new("node")
                .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .args([
                    format!("test/fixtures/{helper}.mjs"),
                    action.into(),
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
        let project = ids["projects"][1].as_str().unwrap();
        let parent = OrdinarySavedNavigation::create_disconnected_muse(
            profile.clone(),
            project,
            ids["chats"][3].as_str(),
            "Shared native source",
            until(),
        )
        .unwrap();
        run("native-cold-msp-fork", "seed", &[&parent, mode]);
        let admission = OrdinaryMspReview::load(profile.clone(), project, &parent, until())
            .unwrap()
            .prepare(until())
            .unwrap();
        let command = admission.command_id().to_owned();
        crate::process::with_inert_interactive(project, &parent, mode, &command, |peer| {
            let mut saved = admission.confirm(peer.opened(), until()).unwrap();
            let review = saved.review_native_fork(peer, until()).unwrap();
            assert!(!review
                .cuts
                .iter()
                .any(|c| c.message_id == "50dacbf7-c815-4975-8bda-bf6f3e859390"));
            let id = review
                .cuts
                .iter()
                .find(|c| c.role == "user" && c.turn_id == "fork-turn-one")
                .unwrap()
                .message_id
                .clone();
            assert!(saved
                .begin_native_fork(peer, &review, Some("not-saved"), until())
                .is_err());
            saved.original_public_fork_fixture(peer,&review,&id,expect_child,mode=="fork-late-create");

        });
        if !expect_child {
            let rows = super::super::closed_code_composer::OrdinarySavedTranscript::control_receipts(
                profile.clone(), project, &parent, until()).unwrap();
            assert!(rows.iter().any(|r| r.kind == "Fork" && r.needs_review
                && r.status == "unknown" && r.command.is_some() && r.at.is_some()));
        }
        run(
            "native-cold-msp-fork",
            "verify",
            &[
                &parent,
                if expect_child {
                    "child"
                } else if mode == "fork-late-create" {
                    "late"
                } else {
                    "lost"
                },
            ],
        );
    }
}
