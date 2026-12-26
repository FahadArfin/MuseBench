// Reproduce opening a new draft from the project hub after a saved turn
// changed a large real Git checkout. All paths belong to this test's profile.
#[test]
fn workspace_chat_after_mixed_git_turn_is_ready_for_review() {
    use super::super::closed_code_composer::{
        OrdinarySavedComposer, OrdinarySavedNavigation as Nav, OrdinarySavedReports,
        SavedExecReview, SavedReportPage, SavedReportRequest, SavedReportView,
    };
    use crate::process::{OrdinaryWorker, SavedTurnProgress};
    use crate::windows_services::VerifiedMuseExecutable;
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("chat-after-diff").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    roots.initialize_new_controller().unwrap();
    let (_, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(30);
    let project = Nav::create_project(
        profile.clone(), None, None, "MuseBench Desktop", "", "", until(),
    ).unwrap();
    let root = fs::read_dir(projects).unwrap().map(|entry| entry.unwrap().path())
        .find(|dir| dir.is_dir()).expect("managed project");
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    let body = "// Line of example content in a disposable project.\n".repeat(346);
    for i in 0..726 {
        fs::write(src.join(format!("ordinary_{i:04}.rs")), format!("// file {i}\n{body}")).unwrap();
    }
    fs::write(root.join(".gitignore"), b"!/src/\n!/src/zz_added_*.txt\n").unwrap();
    fs::write(src.join("zz_removed.txt"), b"first\nsecond\n").unwrap();
    fs::write(src.join("zz_logo.bin"), [0, 1, 2]).unwrap();
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .current_dir(&root)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_CONFIG_COUNT")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["-c", "core.autocrlf=false"])
            .args(args)
            .output().unwrap();
        assert!(result.status.success(), "git {args:?}: {}", result.status);
    };
    git(&["init", "-q", "--template="]);
    git(&["config", "core.ignorecase", "true"]);
    git(&["add", "--", "."]);
    let task = Nav::create_disconnected_muse(
        profile.clone(), &project, None, "Review the sidebar changes", until(),
    ).expect("original draft");
    OrdinarySavedComposer::open(profile.clone(), &project, &task, until()).unwrap()
        .save_text("Review this local note Ω.", "chat", until()).unwrap();
    let result = VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let review = SavedExecReview::load(profile.clone(), &project, &task, until())
            .expect("original review");
        OrdinaryWorker::run_saved_turn(review, image, selection, &AtomicBool::new(false), |event| {
            if matches!(event, SavedTurnProgress::Accepted) {
                fs::write(src.join("ordinary_0001.rs"), format!("// changed\n{body}")).unwrap();
                fs::remove_file(src.join("zz_removed.txt")).unwrap();
                fs::write(src.join("zz_logo.bin"), [0, 1, 3]).unwrap();
                for i in 0..11 {
                    fs::write(src.join(format!("zz_added_{i:02}.txt")), format!("item {i}\n")).unwrap();
                }
            }
        }).unwrap()
    });
    assert_eq!(result.result, "completed");
    assert!(result.cleanup_confirmed);
    let SavedReportPage::Files { items, revision, .. } = OrdinarySavedReports::file_index(
        profile.clone(), &project, &task, &result.prompt_id, until(),
    ).expect("saved files") else { panic!("missing saved file list"); };
    let file = items.iter().find(|file| file.path == "src/ordinary_0001.rs").unwrap();
    let request = SavedReportRequest::File {
        run: result.prompt_id.clone(), revision, path: file.path.clone(),
        view: SavedReportView::Changes, page: 0,
    };
    let mut composer = OrdinarySavedComposer::open(profile.clone(), &project, &task, until()).unwrap();
    composer.set_run_file_reviewed(&request, file.review_token.as_deref().unwrap(), true, until())
        .expect("mark the changed file reviewed");
    drop((composer, roots, profile));

    // Match a user reopening the saved profile in a separate app instance.
    let profile = Arc::new(reopen_inner(
        &fixture.root.join("chat-after-diff"),
        PolicySource::Test(fixture.local.clone(), fixture.roaming.clone()),
    ).expect("reopen saved profile"));
    let sidebar = OrdinaryWorker::open_bootstrap_sidebar(profile.clone(), until()).unwrap().unwrap();
    assert_eq!(sidebar["active"]["projectId"], project);
    assert_eq!(sidebar["active"]["taskId"], task);
    Nav::select(profile.clone(), Some(&project), Some(&task), &project, None, until())
        .expect("select the project from the sidebar");
    let start = Instant::now();
    let fresh = Nav::create_workspace_chat(
        profile.clone(), Some(&project), Some(&task), &project, "test", true,
        &crate::ordinary_profile::NewChatDefaults::default(), &[],
        until(),
    );
    eprintln!("new draft after a mixed Git turn: {:?}", start.elapsed());
    let fresh = fresh.expect("new draft after a mixed Git turn");
    assert_ne!(fresh, task);
    let sidebar = OrdinaryWorker::read_bootstrap_sidebar(profile.clone(), until()).unwrap().unwrap();
    assert_eq!(sidebar["active"]["taskId"], fresh);
    let review = SavedExecReview::load(profile, &project, &fresh, until())
        .expect("new draft review");
    assert_eq!(review.input().draft_text, "test");
}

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
