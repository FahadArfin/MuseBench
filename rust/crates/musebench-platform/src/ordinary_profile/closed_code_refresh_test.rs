#[test]
fn worker_free_file_refresh_matches_original_and_invalidates_stale_checks() {
    use super::super::closed_code_composer::{
        OrdinarySavedGuidance, OrdinarySavedNavigation, OrdinarySavedSchedules, SavedCheckOutputs,
        SavedCodeRefresh, SavedGuidanceField, SavedProjectChecks, SavedReportContent,
        SavedReportView,
    };
    use sha2::Digest;
    use std::{
        process::Command,
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };
    let mut expected = None;
    for reference in [true, false] {
        let fixture = short_git_fixture();
        let profile = Arc::new(fixture.create("db").unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let original = |mode: &str| {
            let output = Command::new("node")
                .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .args([
                    "test/fixtures/native-cold-refresh.mjs",
                    mode,
                    &data,
                    &projects,
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}: {}",
                mode,
                String::from_utf8_lossy(&output.stderr)
            );
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
        };
        let seed = original("seed");
        let p = seed["project"].as_str().unwrap();
        let t = seed["task"].as_str().unwrap();
        let d = || Instant::now() + Duration::from_secs(20);
        let image = Arc::new(
            crate::windows_services::VerifiedGoalNode::pinned_fixture(
                Path::new("C:/Program Files/nodejs/node.exe"),
                "refresh",
            )
            .unwrap(),
        );
        let scripts = || SavedProjectChecks::inspect(profile.clone(), p, Some(t), d());
        assert_eq!(
            scripts()
                .unwrap()
                .review_script("verify", image, "refresh", d())
                .unwrap()
                .run(&AtomicBool::new(false), Duration::from_secs(6))
                .unwrap()
                .status,
            "passed"
        );
        original("stage");
        if reference {
            let proof = original("original");
            assert_eq!(proof["check"], "stale");
            assert!(proof["accepted"].is_null());
            assert!(proof["preview"].is_null());
            assert_eq!(proof["changes"].as_array().unwrap().len(), 5);
            assert_eq!(proof["draft"], "keep this draft");
            assert_eq!(proof["receipts"][0]["status"], "passed");
            expected = Some(proof);
        } else {
            let refresh = || SavedCodeRefresh::review(profile.clone(), p, Some(t), d()).unwrap();
            let stale = refresh();
            OrdinarySavedGuidance::open(
                profile.clone(),
                p,
                Some(t),
                SavedGuidanceField::Project,
                d(),
            )
            .unwrap()
            .save("Keep independent instructions", d())
            .unwrap();
            assert!(stale.apply(d()).is_err());
            let result = refresh().apply(d()).unwrap();
            assert!(result.check_stale);
            assert_eq!(result.changes.len(), 5);
            assert_eq!(result.scripts, 2);
            let oracle = expected.as_ref().unwrap();
            for (index, change) in result.changes.iter().enumerate() {
                let read = |view, page| result.read_change(index, view, page, d());
                if change.binary {
                    assert!(
                        matches!(read(SavedReportView::Changes, 0).unwrap(), SavedReportContent::Message(m) if m.contains("Binary"))
                    );
                    continue;
                }
                let file = &oracle["diff"][&change.path];
                if change.path == "guide.txt" {
                    match read(SavedReportView::Changes, 0).unwrap() {
                        SavedReportContent::Comparison { before, after } => {
                            assert_eq!(file["beforeText"], before);
                            assert_eq!(file["afterText"], after);
                        }
                        _ => panic!("missing original text comparison"),
                    }
                }
                for (mode, side, missing) in [
                    (SavedReportView::Before, "before", change.status == "added"),
                    (SavedReportView::After, "after", change.status == "deleted"),
                ] {
                    let read_page = |page| match read(mode, page).unwrap() {
                        SavedReportContent::TextPage { text, pages } => (text, pages),
                        SavedReportContent::Message(message)
                            if missing && message.contains("no file") =>
                        {
                            (String::new(), 1)
                        }
                        _ => panic!("missing original stored text"),
                    };
                    let (start, pages) = read_page(0);
                    let first = format!("{:x}", sha2::Sha256::digest(start.as_bytes()));
                    assert_eq!(file[side]["first"], first);
                    assert_eq!(file[side]["pages"], pages);
                    if pages > 1 {
                        let (last, count) = read_page(pages - 1);
                        assert_eq!(count, pages);
                        assert_eq!(
                            file[side]["last"],
                            format!("{:x}", sha2::Sha256::digest(last.as_bytes()))
                        );
                    }
                }
            }
            let guide = Path::new(seed["root"].as_str().unwrap()).join("guide.txt");
            let index = result
                .changes
                .iter()
                .position(|r| r.path == "guide.txt")
                .unwrap();
            std::fs::write(
                &guide,
                "changed independently while the comparison was open",
            )
            .unwrap();
            assert!(result
                .read_change(index, SavedReportView::After, 0, d())
                .is_err());
            std::fs::write(&guide, "a\nchanged\n").unwrap();
            let outputs = SavedCheckOutputs::inspect(profile.clone(), p, t, d()).unwrap();
            assert_eq!(outputs.items().len(), 1);
            let page = outputs.read(&outputs.items()[0].id, 0, "", d()).unwrap();
            assert!(page.display_text.contains("verified original files"));
            let guidance = OrdinarySavedGuidance::open(
                profile.clone(),
                p,
                Some(t),
                SavedGuidanceField::Project,
                d(),
            )
            .unwrap();
            assert_eq!(guidance.text(), "Keep independent instructions");
            let schedules = OrdinarySavedSchedules::open(profile.clone(), p, Some(t), d()).unwrap();
            assert!(schedules.rows().is_empty());
            OrdinarySavedNavigation::workflows(profile.clone(), p, Some(t), d()).unwrap();
            let before = original("read");
            assert_eq!(Some(&before), expected.as_ref());
            // Repeated observations and a new command review use the independent original selected scripts.
            assert_eq!(refresh().apply(d()).unwrap().revision, result.revision);
            assert!(scripts()
                .unwrap()
                .scripts()
                .any(|(name, _, ok)| name == "again" && ok));
        }
    }
}
