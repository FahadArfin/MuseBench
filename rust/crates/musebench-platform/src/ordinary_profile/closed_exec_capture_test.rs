#[test]
fn saved_turn_captures_changed_original_files_on_plain_and_git_workspaces() {
    use super::super::closed_code_composer::{
        OrdinarySavedComposer, OrdinarySavedNavigation as Nav, SavedExecReview,
    };
    use crate::process::{OrdinaryWorker, SavedTurnProgress};
    use crate::windows_services::VerifiedMuseExecutable;
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};
    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        for flavor in ["plain", "git", "damaged"] {
            let fixture = Fixture::new();
            let profile = Arc::new(fixture.create("capture").unwrap());
            let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
            let (data, projects) = roots.work_rehome_paths().unwrap();
            let until = || Instant::now() + Duration::from_secs(12);
            let run = |helper: &str, action: &str, args: &[&str]| -> Value {
                let result = Command::new("node")
                    .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                    .arg(format!("test/fixtures/{helper}.mjs"))
                    .args([action, &data, &projects])
                    .args(args)
                    .output()
                    .unwrap();
                assert!(
                    result.status.success(),
                    "{helper} {action}: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
                serde_json::from_slice(&result.stdout).unwrap()
            };
            let ids = run("native-cold-navigation", "seed", &[]);
            let project = ids["projects"][1].as_str().unwrap();
            let task = Nav::create_disconnected_muse(
                profile.clone(),
                project,
                ids["chats"][3].as_str(),
                "Source report",
                until(),
            )
            .unwrap();
            let draft = run("native-cold-exec-turn", "seed", &[&task]);
            if flavor == "git" {
                let mut composer =
                    OrdinarySavedComposer::open(profile.clone(), project, &task, until()).unwrap();
                composer
                    .save_text(draft["draft"].as_str().unwrap(), "plan", until())
                    .unwrap();
            }
            let seeded = run("native-cold-source-report", "setup", &[&task, flavor]);
            let root = Path::new(seeded["root"].as_str().unwrap());
            let objects = Path::new(&data).join("source-objects");
            let blob = |s: &str| objects.join(format!("{:x}", Sha256::digest(s.as_bytes())));
            if flavor == "git" {
                let ambiguous = root.join("unknown-global-rule.tmp");
                std::fs::write(
                    &ambiguous,
                    "Never capture without a qualified Git ignore decision.",
                )
                .unwrap();
                assert!(SavedExecReview::load(profile.clone(), project, &task, until()).is_err());
                assert!(!blob("Never capture without a qualified Git ignore decision.").exists());
                std::fs::remove_file(ambiguous).unwrap();
            }
            if flavor == "plain" {
                let stale =
                    SavedExecReview::load(profile.clone(), project, &task, until()).unwrap();
                std::fs::write(root.join("edit.txt"), "External change after review\n").unwrap();
                let binary = std::env::current_exe().unwrap();
                assert!(
                    stale
                        .prepare(binary.to_str().unwrap(), Some("1.4.14"), until())
                        .is_err()
                );
                assert!(!blob("External change after review\n").exists());
                std::fs::write(root.join("edit.txt"), "head\nold\nend\n").unwrap();
            }
            let review = SavedExecReview::load(profile.clone(), project, &task, until())
                .expect("review eligible source");
            assert!(
                !blob("Gone after dispatch\n").exists(),
                "review must not publish source objects"
            );
            let stop = AtomicBool::new(false);
            let mut changed = false;
            let result =
                OrdinaryWorker::run_saved_turn(review, image.clone(), selection, &stop, |event| {
                    if !matches!(event, SavedTurnProgress::Accepted) {
                        return;
                    }
                    // Independent fixture edits after actual process acceptance.
                    // The sealed inert peer has no file-writing or provider code.
                    assert!(blob("Gone after dispatch\n").is_file());
                    std::fs::write(root.join("edit.txt"), "head\nnew line\nend\n").unwrap();
                    std::fs::write(root.join("large.txt"), vec![b'b'; 131073]).unwrap();
                    std::fs::write(root.join("binary.bin"), [0u8, 4, 8]).unwrap();
                    std::fs::remove_file(root.join("remove.txt")).unwrap();
                    std::fs::write(root.join("created.txt"), "New source object\n").unwrap();
                    if flavor == "git" {
                        std::fs::write(root.join("ignored.log"), "changed ignored content")
                            .unwrap();
                    }
                    if flavor == "damaged" {
                        std::fs::write(blob("New source object\n"), "invalid prior bytes").unwrap();
                    }
                    changed = true;
                })
                .expect("ordinary saved turn");
            assert!(changed);
            assert_eq!(result.result, "completed");
            assert!(result.cleanup_confirmed);
            let oracle = run(
                "native-cold-source-report",
                "verify",
                &[&task, flavor, &result.prompt_id],
            );
            assert_eq!(oracle["verified"], true);
            verify_saved_report_pages(
                profile.clone(),
                project,
                &task,
                &result.prompt_id,
                flavor,
                oracle["revision"].as_str(),
            );
            eprintln!(
                "{flavor} source report {}: {}",
                oracle["status"], oracle["revision"]
            );
        }
    });
}
