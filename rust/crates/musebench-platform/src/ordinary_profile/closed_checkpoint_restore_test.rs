#[test]
fn saved_checkpoint_review_restores_create_replace_delete_with_original_backup_and_pending_receipt()
{
    use super::super::closed_code_composer::{
        ColdComposerError as Error, OrdinaryCheckpointReview as Review,
    };
    use serde_json::Value;
    use std::process::Command;
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("checkpoint").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(16);
    let node = |file: &str, action: &str, args: &[&str]| -> Value {
        let result = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{file}.mjs"))
            .args([action, &data, &projects])
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{file} {action}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice(&result.stdout).unwrap()
    };
    let nav = node("native-cold-navigation", "seed", &[]);
    let task = nav["chats"][3].as_str().unwrap();
    let project = nav["projects"][1].as_str().unwrap();
    let facts = node("native-cold-checkpoint-restore", "seed", &[task]);
    let folder = Path::new(facts["folder"].as_str().unwrap());
    let checkpoint = facts["checkpoint"].as_str().unwrap();
    let directory = |path: &Path| {
        crate::windows_services::ProjectDirectory::for_checkpoint_fixture(path).unwrap()
    };
    let open = |id| Review::load(profile.clone(), project, task, id, until());
    let list = Review::list(profile.clone(), project, task, until()).unwrap();
    assert!(list.checkpoints.iter().any(|i| i.id == checkpoint));
    // The seed records a genuine original-controller one-file restore.
    let imported = list.operation_details.first().unwrap();
    assert_eq!(imported.status, "completed");
    assert_eq!(imported.paths.iter().map(|p| (p.path.as_str(), p.state)).collect::<Vec<_>>(),
        [("anchor.txt", "Recorded completed")]);
    let picked = vec![
        "nested/create.txt".into(),
        "replace.txt".into(),
        "delete.txt".into(),
    ];
    let wrong = open(checkpoint).unwrap();
    assert!(
        wrong
            .apply(
                &picked,
                directory(folder.parent().unwrap()),
                || true,
                until()
            )
            .is_err()
    );
    let stale = open(checkpoint).unwrap();
    std::fs::write(
        folder.join("replace.txt"),
        "Third-party edit after comparison\n",
    )
    .unwrap();
    assert_eq!(
        stale
            .apply(&picked, directory(folder), || true, until())
            .err(),
        Some(Error::Stale)
    );
    assert_eq!(
        std::fs::read(folder.join("replace.txt")).unwrap(),
        b"Third-party edit after comparison\n"
    );
    std::fs::write(folder.join("replace.txt"), "current changed version\n").unwrap();
    let review = open(checkpoint).unwrap();
    assert_eq!(review.revision, facts["revision"]);
    assert_eq!(review.paths.iter().filter(|r| r.restorable).count(), 3);
    let applied = review
        .apply(&picked, directory(folder), || true, until())
        .expect("verified multi-file restore");
    assert_eq!(applied.files, 3);
    let verified = node(
        "native-cold-checkpoint-restore",
        "verify",
        &[task, &applied.backup_id],
    );
    assert_eq!(verified["verified"], true);
    let list = Review::list(profile.clone(), project, task, until()).unwrap();
    let completed = list.operation_details.first().unwrap();
    assert_eq!(completed.status, "completed");
    assert_eq!(completed.paths.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(),
        ["nested/create.txt", "replace.txt", "delete.txt"]);
    assert!(completed.paths.iter().all(|p| p.state == "Recorded completed"));
    // Revoking a grant immediately after the first actual publication must
    // leave its original pending record and the pre-restore checkpoint.
    let redo = open(&applied.backup_id).unwrap();
    let paths = vec!["replace.txt".to_owned(), "delete.txt".to_owned()];
    let current =
        || std::fs::read(folder.join("replace.txt")).is_ok_and(|b| b == b"original version\n");
    assert_eq!(
        redo.apply(&paths, directory(folder), current, until())
            .err(),
        Some(Error::Unknown)
    );
    let read = node("native-cold-checkpoint-restore", "verify-pending", &[task]);
    assert_eq!(read["pending"], "replace.txt");
    let list = Review::list(profile.clone(), project, task, until()).unwrap();
    let pending = list.operation_details.first().unwrap();
    assert_eq!(pending.status, "applying");
    assert_eq!(pending.paths.iter().map(|p| (p.path.as_str(), p.state)).collect::<Vec<_>>(),
        [("replace.txt", "Pending · outcome unknown"), ("delete.txt", "Unattempted")]);
    assert!(open(checkpoint).is_err());
}


#[test]
fn saved_checkpoint_review_reports_authoritative_completed_prefix_pending_and_unattempted()
{
    use super::super::closed_code_composer::{
        ColdComposerError as Error, OrdinaryCheckpointReview as Review,
    };
    use serde_json::Value;
    use std::process::Command;
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("checkpoint-prefix").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let until = || Instant::now() + Duration::from_secs(16);
    let node = |file: &str, action: &str, args: &[&str]| -> Value {
        let result = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(format!("test/fixtures/{file}.mjs"))
            .args([action, &data, &projects])
            .args(args)
            .output().unwrap();
        assert!(result.status.success(), "{file} {action}: {}", String::from_utf8_lossy(&result.stderr));
        serde_json::from_slice(&result.stdout).unwrap()
    };
    let nav = node("native-cold-navigation", "seed", &[]);
    let task = nav["chats"][3].as_str().unwrap();
    let project = nav["projects"][1].as_str().unwrap();
    let facts = node("native-cold-checkpoint-restore", "seed", &[task]);
    let folder = Path::new(facts["folder"].as_str().unwrap());
    let checkpoint = facts["checkpoint"].as_str().unwrap();
    let directory = || crate::windows_services::ProjectDirectory::for_checkpoint_fixture(folder).unwrap();

    let original = Review::load(profile.clone(), project, task, checkpoint, until()).unwrap();
    let restored = original.apply(
        &["nested/create.txt".into(), "replace.txt".into(), "delete.txt".into()],
        directory(), || true, until(),
    ).unwrap();
    let redo = Review::load(profile.clone(), project, task, &restored.backup_id, until()).unwrap();
    // First a replacement completes and is journaled. Admitting the second
    // (create) publishes its bytes, then the grant is revoked before the
    // completion entry. The third (delete) has never been admitted.
    let paths = vec!["replace.txt".into(), "delete.txt".into(), "nested/create.txt".into()];
    // Preparing a create reserves an empty file before the final grant check.
    // Revoke only after the actual publication, when its bytes are readable.
    let authorized = || !std::fs::read(folder.join("delete.txt"))
        .is_ok_and(|bytes| bytes == b"created since checkpoint\n");
    assert_eq!(redo.apply(&paths, directory(), authorized, until()).err(), Some(Error::Unknown));

    assert_eq!(std::fs::read(folder.join("replace.txt")).unwrap(), b"current changed version\n");
    assert_eq!(std::fs::read(folder.join("delete.txt")).unwrap(), b"created since checkpoint\n");
    assert_eq!(std::fs::read(folder.join("nested/create.txt")).unwrap(), b"originally present\n");
    let list = Review::list(profile.clone(), project, task, until()).unwrap();
    let op = list.operation_details.first().unwrap();
    assert_eq!(op.status, "applying");
    assert_eq!(op.paths.iter().map(|p| (p.path.as_str(), p.state)).collect::<Vec<_>>(),
        [("replace.txt", "Recorded completed"),
         ("delete.txt", "Pending · outcome unknown"),
         ("nested/create.txt", "Unattempted")]);
    assert!(Review::load(profile, project, task, checkpoint, until()).is_err());
}
