//! Private desktop test. Replay a local Rust source change in a fresh
//! managed Git project and compare the native saved report to Git itself.
use super::*;
use musebench_platform::{
    ordinary_profile::{
        OrdinarySavedComposer, OrdinarySavedNavigation as Nav, OrdinarySavedReports,
        SavedExecReview, SavedReportContent, SavedReportPage, SavedReportRequest, SavedReportView,
    },
    process::{OrdinaryWorker, SavedTurnProgress},
    windows_services::VerifiedMuseExecutable,
};
use std::{collections::BTreeMap, fs, path::Path, process::Command, sync::atomic::AtomicBool};

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_CONFIG_COUNT")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "NUL")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "user.name=MuseBench Test",
            "-c",
            "user.email=review@example.invalid",
            "-c",
            "core.autocrlf=false",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed ({})",
        output.status
    );
    String::from_utf8(output.stdout).unwrap()
}

fn copy_sources(from: &str, to: &Path) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        assert!(
            entry.file_type().unwrap().is_file() && path.extension().is_some_and(|x| x == "rs")
        );
        fs::copy(&path, to.join(entry.file_name())).unwrap();
    }
}

pub(super) fn seed(profile: &Arc<OrdinaryProfile>, path: &Path) {
    seed_after(profile, path, None);
}

pub(in crate::ordinary_startup_view) fn seed_after(
    profile: &Arc<OrdinaryProfile>, path: &Path, prior: Option<&Selection>,
) -> String {
    let until = || Instant::now() + Duration::from_secs(30);
    let projects = path.join("new-projects");
    let existing = fs::read_dir(&projects)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    let project = Nav::create_project(
        profile.clone(),
        prior.map(|s| s.project_id.as_str()),
        prior.and_then(|s| s.task_id.as_deref()),
        "MuseBench Desktop",
        "",
        "",
        until(),
    )
    .unwrap();
    let root = fs::read_dir(&projects)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|dir| dir.is_dir() && !existing.contains(dir))
        .expect("managed project");
    let src = root.join("src");
    fs::create_dir(&src).unwrap();
    copy_sources("base", &src);
    let variant = std::env::var("MUSEBENCH_VISUAL_DIFF");
    let mixed = variant.as_deref() == Ok("mixed");
    let uncertain = variant.as_deref() == Ok("uncertain");
    if mixed {
        // Declare the exact test additions locally. The native reader cannot
        // assume a user's global Git excludes are empty.
        fs::write(root.join(".gitignore"), b"!/src/\n!/src/zz_added_*.txt\n").unwrap();
        fs::write(src.join("zz_removed.txt"), b"first\nsecond\n").unwrap();
        fs::write(src.join("zz_logo.bin"), [0, 1, 2]).unwrap();
    }
    git(&root, &["init", "-q", "--template="]);
    git(&root, &["config", "core.ignorecase", "true"]);
    git(&root, &["add", "--", "."]);
    git(&root, &["commit", "-qm", "Base desktop sources"]);
    let task = Nav::create_disconnected_muse(
        profile.clone(),
        &project,
        None,
        "Review the sidebar changes",
        until(),
    )
    .unwrap();
    OrdinarySavedComposer::open(profile.clone(), &project, &task, until())
        .unwrap()
        // The bundled inert CLI accepts this fixed input only.
        .save_text("Review this local note Ω.", "chat", until())
        .unwrap();
    let result = VerifiedMuseExecutable::with_private_window_saved_turn(|image, selection, _| {
        let review = SavedExecReview::load(profile.clone(), &project, &task, until())
            .expect("review saved chat");
        OrdinaryWorker::run_saved_turn(review, image, selection, &AtomicBool::new(false), |event| {
            if matches!(event, SavedTurnProgress::Accepted) {
                eprintln!("replay: dispatched");
                copy_sources("update", &src);
                if uncertain {
                    fs::write(src.join("zz_opaque.txt"), b"not-in-saved-report").unwrap();
                }
                if mixed {
                    fs::remove_file(src.join("zz_removed.txt")).unwrap();
                    fs::write(src.join("zz_logo.bin"), [0, 1, 3]).unwrap();
                    for i in 0..11 {
                        fs::write(
                            src.join(format!("zz_added_{i:02}.txt")),
                            format!("first\nsecond {i}\n"),
                        )
                        .unwrap();
                    }
                }
            }
        })
        .expect("saved turn")
    });
    assert_eq!(result.result, "completed");
    assert!(result.cleanup_confirmed);
    if mixed {
        // Include new files in Git's independent comparison. This index
        // belongs only to the freshly initialized private fixture.
        git(&root, &["add", "--", "src"]);
    }
    let raw = git(&root, &["diff", "--no-ext-diff", "--numstat", "HEAD"]);
    let mut expected = BTreeMap::new();
    for line in raw.lines() {
        let row: Vec<_> = line.split('\t').collect();
        assert_eq!(row.len(), 3);
        expected.insert(
            row[2],
            if row[0] == "-" && row[1] == "-" {
                None
            } else {
                Some((
                    row[0].parse::<u64>().unwrap(),
                    row[1].parse::<u64>().unwrap(),
                ))
            },
        );
    }
    assert!(expected.len() > 1);
    if uncertain {
        assert_eq!(
            git(&root, &["ls-files", "--others", "--exclude-standard"]).trim(),
            "src/zz_opaque.txt"
        );
    }
    let SavedReportPage::Files {
        items,
        scope_note,
        revision,
        status,
        ..
    } = OrdinarySavedReports::file_index(
        profile.clone(),
        &project,
        &task,
        &result.prompt_id,
        until(),
    )
    .unwrap()
    else {
        panic!("no file index")
    };
    assert_eq!(items.len(), expected.len(), "{status}");
    assert_eq!(scope_note.is_some(), uncertain);
    if uncertain {
        assert!(items.iter().all(|item| item.review_token.is_none()));
    }
    for file in &items {
        assert_eq!(
            file.counts,
            expected
                .remove(file.path.as_str())
                .expect("unexpected captured path"),
            "{}",
            file.path
        );
        assert_eq!(file.binary, file.path.ends_with(".bin"));
        assert!(!file.approximate && !file.reviewed);
        if mixed
            && matches!(
                file.path.as_str(),
                "src/zz_added_00.txt" | "src/zz_removed.txt" | "src/zz_logo.bin"
            )
        {
            let req = SavedReportRequest::File {
                run: result.prompt_id.clone(),
                revision: revision.clone(),
                path: file.path.clone(),
                view: SavedReportView::Changes,
                page: 0,
            };
            let SavedReportPage::File { item, content, .. } =
                OrdinarySavedReports::read(profile.clone(), &project, &task, &req, until())
                    .unwrap()
            else {
                panic!("missing changed file")
            };
            assert!(item.review_block.is_none());
            let destination =
                musebench_platform::ordinary_profile::SavedProjectLauncher::prepare_code_file(
                    profile.clone(),
                    &project,
                    &task,
                    root.to_str().unwrap(),
                    &req,
                    until(),
                );
            if file.status == "added" {
                let target = destination.expect("added source should open");
                assert_eq!(Path::new(target.file()), root.join(&file.path));
                assert_eq!(target.line(), Some(1));
                assert!(!target.launch(|| false));
            } else {
                assert!(
                    destination.is_err(),
                    "binary and deleted files never launch"
                );
            }
            match (file.status.as_str(), content) {
                ("added", SavedReportContent::Comparison { before, after }) => {
                    assert!(before.is_empty());
                    assert_eq!(after, "first\nsecond 0\n");
                }
                ("deleted", SavedReportContent::Comparison { before, after }) => {
                    assert_eq!(before, "first\nsecond\n");
                    assert!(after.is_empty());
                }
                ("modified", SavedReportContent::Message(_)) if file.binary => {}
                _ => panic!("incorrect comparison for {}", file.path),
            }
        }
    }
    assert!(expected.is_empty() && !revision.is_empty());
    fs::write("git-numstat.tsv", raw).unwrap();
    fs::write(
        "capture.json",
        serde_json::to_vec_pretty(&serde_json::json!({
            "project":project,"task":task,"run":result.prompt_id,"revision":revision,
            "files":items.iter().map(|f|(&f.path, f.counts)).collect::<Vec<_>>()
        }))
        .unwrap(),
    )
    .unwrap();
    project
}

pub(super) async fn exercise(this: &WeakEntity<OrdinaryStartupView>, cx: &mut AsyncWindowContext) {
    wait_when(this, cx, Stage::SeededChat).await;
    this.update_in(cx, |v, w, cx| {
        assert!(v.workspace_shortcut(&Keystroke::parse("ctrl-.").unwrap(), w, cx));
    })
    .unwrap();
    capture_when(this, cx, "diff-summary.jpg", Stage::ReviewSummary).await;
    this.update_in(cx, |v, w, cx| v.fixture_open_first_change(w, cx))
        .unwrap();
    capture_when(this, cx, "diff-review.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, _, cx| v.fixture_toggle_review_tools(cx))
        .unwrap();
    capture_when(this, cx, "diff-tools.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, w, cx| {
        assert!(v.workspace_shortcut(&Keystroke::parse("escape").unwrap(), w, cx));
        assert!(v.summary_diff_visible());
        assert!(v.keyboard.review_tools.is_focused(w));
    })
    .unwrap();
    for name in ["diff-before.jpg", "diff-after.jpg"] {
        this.update_in(cx, |v, w, cx| v.fixture_cycle_version(w, cx))
            .unwrap();
        capture_when(this, cx, name, Stage::SeededChat).await;
    }
    this.update_in(cx, |v, w, cx| v.fixture_cycle_version(w, cx))
        .unwrap();
    wait_when(this, cx, Stage::SeededChat).await;
    if std::env::var("MUSEBENCH_VISUAL_DIFF").as_deref() == Ok("uncertain") {
        return;
    }
    // Resolve the exact same editor selection as the icon, with a denied
    // foreground grant. Never start a third-party program in this test.
    let editor = this
        .update_in(cx, |v, _, _| {
            v.quick_editor_target().expect("editor selection")
        })
        .unwrap();
    let first = editor.clone();
    cx.background_executor()
        .spawn(async move {
            let target = first.prepare().expect("held working copy");
            assert!(Path::new(target.file()).ends_with("src/ordinary_chat_summary.rs"));
            assert_eq!(target.line(), Some(95));
            assert!(!target.launch(|| false));
        })
        .await;
    this.update_in(cx, |v, w, cx| v.fixture_review_change(false, w, cx))
        .unwrap();
    capture_when(this, cx, "diff-reviewed.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, w, cx| v.fixture_review_change(true, w, cx))
        .unwrap();
    capture_when(this, cx, "diff-next.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, w, cx| {
        v.fixture_expect_change(1, false);
        assert!(
            !editor.current(v),
            "previous editor selection survived a file change"
        );
        assert!(v.workspace_shortcut(&Keystroke::parse("shift-f7").unwrap(), w, cx));
    })
    .unwrap();
    wait_when(this, cx, Stage::SeededChat).await;
    this.update_in(cx, |v, w, cx| {
        v.fixture_expect_change(0, true);
        assert!(v.workspace_shortcut(&Keystroke::parse("escape").unwrap(), w, cx));
        assert!(!v.summary_diff_visible());
        v.toggle_summary(cx);
    })
    .unwrap();
    capture_when(this, cx, "diff-progress.jpg", Stage::ReviewSummary).await;
    this.update_in(cx, |v, w, cx| {
        assert_eq!(v.fixture_reviewed_count(), 1);
        v.toggle_summary(cx);
        let m = v
            .messages
            .iter()
            .rev()
            .find(|m| m.role == "assistant" && m.turn_id.is_some())
            .unwrap();
        let target = reply_actions::ReplyTarget {
            message: m.id.clone(),
            revision: m.response_revision().into(),
            turn: m.turn_id.clone(),
        };
        v.read_reply_changes(target, w, cx);
    })
    .unwrap();
    capture_when(this, cx, "diff-files.jpg", Stage::SeededChat).await;
    if std::env::var("MUSEBENCH_VISUAL_DIFF").as_deref() == Ok("mixed") {
        this.update_in(cx, |v, _, cx| v.fixture_next_page(cx))
            .unwrap();
        capture_when(this, cx, "diff-last.jpg", Stage::SeededChat).await;
    }
    this.update_in(cx, |v, _, cx| v.fixture_filter_remaining(cx))
        .unwrap();
    capture_when(this, cx, "diff-remaining.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, w, cx| {
        let run = v
            .messages
            .iter()
            .rev()
            .find(|m| m.role == "assistant")
            .unwrap()
            .turn_id
            .as_deref()
            .unwrap();
        assert!(v.summary_diff_visible() && v.reports.has_reply_capture(run));
        v.fixture_open_remaining(w, cx);
    })
    .unwrap();
    capture_when(this, cx, "diff-filtered.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, w, cx| {
        v.fixture_expect_change(1, false);
        assert!(!v.workspace_shortcut(&Keystroke::parse("shift-f7").unwrap(), w, cx));
        assert!(v.workspace_shortcut(&Keystroke::parse("f7").unwrap(), w, cx));
    })
    .unwrap();
    wait_when(this, cx, Stage::SeededChat).await;
    this.update_in(cx, |v, _, cx| {
        v.fixture_expect_change(2, false);
        v.fixture_reopen_remaining(cx);
    })
    .unwrap();
    capture_when(this, cx, "diff-filtered-reopen.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, w, cx| {
        let escape = Keystroke::parse("escape").unwrap();
        assert!(v.workspace_shortcut(&escape, w, cx));
        assert!(v.summary_diff_visible());
        assert!(v.keyboard.review_files.is_focused(w));
        v.fixture_expect_change(2, false);
    })
    .unwrap();
    wait_when(this, cx, Stage::SeededChat).await;
    this.update_in(cx, |v, w, cx| {
        assert!(v.workspace_shortcut(&Keystroke::parse("escape").unwrap(), w, cx));
        assert!(!v.summary_diff_visible());
    })
    .unwrap();
    let capture: serde_json::Value =
        serde_json::from_slice(&fs::read("capture.json").unwrap()).unwrap();
    let relative = capture["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p[0].as_str().unwrap())
        .min_by_key(|p| p.to_lowercase())
        .unwrap();
    assert_eq!(relative, "src/ordinary_chat_summary.rs");
    let root = fs::read_dir("visual-profile/new-projects")
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.join(".git").is_dir())
        .unwrap();
    let file = root.join(relative);
    let original = fs::read(&file).unwrap();
    let mut changed = original.clone();
    changed.extend_from_slice(
        b"
// Later edit in this disposable checkout
",
    );
    fs::write(&file, changed).unwrap();
    cx.background_executor()
        .spawn(async move {
            assert!(
                editor.prepare().is_none(),
                "working file changed after the review"
            );
        })
        .await;
    this.update_in(cx, |v, _, cx| v.toggle_summary(cx)).unwrap();
    wait_when(this, cx, Stage::ReviewSummary).await;
    this.update_in(cx, |v, w, cx| {
        assert_eq!(v.fixture_reviewed_count(), 0);
        v.fixture_open_first_change(w, cx);
    })
    .unwrap();
    capture_when(this, cx, "diff-stale.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, _, _| {
        v.fixture_review_blocked();
        assert!(v.quick_editor_target().is_none());
    })
    .unwrap();
    this.update_in(cx, |_, w, cx| {
        w.resize(size(px(720.), px(660.)));
        let prefs = serde_json::Map::from_iter([("theme".into(), serde_json::json!("light"))]);
        crate::settings_destination::apply_appearance_preferences(&prefs, w, cx);
        cx.notify();
    })
    .unwrap();
    capture_when(this, cx, "diff-narrow.jpg", Stage::SeededChat).await;
    fs::write(&file, original).unwrap();
    // An unverified sibling added after this run must not invalidate
    // historical review marks or leave a mark button that cannot succeed.
    let sibling = root.join("src/later-scratch.txt");
    fs::write(&sibling, b"not-in-saved-report").unwrap();
    this.update_in(cx, |v, w, cx| v.fixture_recheck(w, cx))
        .unwrap();
    capture_when(this, cx, "diff-untracked.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, _, _| {
        v.fixture_review_untracked();
        assert!(v.quick_editor_target().is_none());
    })
    .unwrap();
    fs::remove_file(sibling).unwrap();
    this.update_in(cx, |v, w, cx| v.fixture_recheck(w, cx))
        .unwrap();
    capture_when(this, cx, "diff-restored.jpg", Stage::SeededChat).await;
    this.update_in(cx, |v, _, _| v.fixture_expect_change(0, true))
        .unwrap();
    assert_eq!(
        git(&root, &["diff", "--no-ext-diff", "--numstat", "HEAD"]),
        fs::read_to_string("git-numstat.tsv").unwrap()
    );
}
