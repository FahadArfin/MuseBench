//! Disposable on-disk migration and rollback readback, without real profiles.
use super::*;
use std::{fs, path::PathBuf};

struct Fixture {
    root: PathBuf,
    source: PathBuf,
    stage: PathBuf,
    destination: PathBuf,
    pins: Vec<u8>,
    manifest: Vec<u8>,
}
impl Fixture {
    fn parent() -> PathBuf {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/ordinary_profile.rs")
            .canonicalize()
            .unwrap();
        let checkout = source
            .ancestors()
            .find(|p| {
                p.join("rust/Cargo.toml").is_file()
                    && p.join("package.json").is_file()
                    && p.join(".git").exists()
            })
            .unwrap();
        let parent = checkout.join("artifacts/p3-ordinary-profile-tests");
        fs::create_dir_all(&parent).unwrap();
        let actual = parent.canonicalize().unwrap();
        assert!(actual.starts_with(checkout.canonicalize().unwrap()));
        let actual = PathBuf::from(
            actual
                .to_string_lossy()
                .strip_prefix(r"\\?\")
                .unwrap_or(&actual.to_string_lossy())
                .to_owned(),
        );
        actual
    }
    fn new() -> Self {
        let actual = Self::parent();
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).unwrap();
        let suffix: String = entropy.iter().map(|b| format!("{b:02x}")).collect();
        let root = actual.join(format!("rollback-review-{suffix}"));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("fake-local")).unwrap();
        fs::create_dir(root.join("fake-roaming")).unwrap();
        let profile = crate::ordinary_profile::disposable_migration_profile(&root);
        let destination = root.join("profile");
        drop(profile);
        let id = "0123456789abcdef0123456789abcdef";
        let source = root.join(format!("MuseBench-Personal-Pins-{id}"));
        let stage = source.join("stages").join(id);
        fs::create_dir_all(stage.join("data")).unwrap();
        fs::write(source.join(".storage-owner.lock"), b"").unwrap();
        fs::write(
            source.join("migration-fixture.json"),
            br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
        )
        .unwrap();
        let bytes = br#"{ "version": 1, "accounts": {} }"#;
        let (pins, manifest) =
            local_migration_pins::portable_pins_payload(bytes, id, &stage).unwrap();
        fs::write(stage.join("data/meta-chat-pins.json"), &pins).unwrap();
        fs::write(stage.join("snapshot-manifest.json"), &manifest).unwrap();
        Self {
            root,
            source,
            stage,
            destination,
            pins,
            manifest,
        }
    }
    fn check_source(&self) {
        assert_eq!(
            fs::read(self.stage.join("data/meta-chat-pins.json")).unwrap(),
            self.pins
        );
        assert_eq!(
            fs::read(self.stage.join("snapshot-manifest.json")).unwrap(),
            self.manifest
        );
    }
    fn apply(&self) {
        let review = review_local_migration_source(&self.source).unwrap();
        assert_eq!(review.choices().len(), 1);
        assert_eq!(review.choices()[0].id, "personal-pins");
        let plan = prepare_local_migration_from_review(review, &self.destination).unwrap();
        let receipt = plan.commit(&["personal-pins".to_owned()]).unwrap();
        assert_eq!(receipt.profile_path, self.destination);
        self.check_source();
    }
}

#[test]
fn pin_only_rollback_reopens_empty_profile_and_refuses_a_stale_edit() {
    let f = Fixture::new();
    f.apply();
    let slot = f.destination.join("source-data/meta-chat-pins.json");
    {
        let reopened =
            crate::ordinary_profile::open_existing_migration_profile(&f.destination).unwrap();
        verify_migration_profile_ready(&reopened).unwrap();
        let (data, _) = reopened.work_rehome_paths().unwrap();
        assert_eq!(
            fs::read(PathBuf::from(data).join("meta-chat-pins.json")).unwrap(),
            f.pins
        );
    }
    let review = prepare_local_rollback(&f.destination).unwrap();
    let edited = br#"{"version":1,"accounts":{ },"edited":true}"#;
    fs::write(&slot, edited).unwrap();
    assert!(review.commit().is_err());
    assert_eq!(fs::read(&slot).unwrap(), edited);
    f.check_source();
    // Restore the reviewed bytes in this disposable test, then re-review.
    fs::write(&slot, &f.pins).unwrap();
    prepare_local_rollback(&f.destination)
        .unwrap()
        .commit()
        .unwrap();
    assert!(!slot.exists());
    f.check_source();
    let reopened =
        crate::ordinary_profile::open_existing_migration_profile(&f.destination).unwrap();
    verify_migration_profile_ready(&reopened).unwrap();
    assert!(initialize_missing_migration_controller(&reopened).unwrap());
    assert!(!initialize_missing_migration_controller(&reopened).unwrap());
    let (data, _) = reopened.work_rehome_paths().unwrap();
    assert!(PathBuf::from(data).join("musebench.sqlite").is_file());
    f.check_source();
    assert!(f.root.join("profile").is_dir());
}

#[test]
fn migration_directory_journal_precedes_each_visible_ancestor() {
    use crate::ordinary_profile::{ProfileError, open_migration_destination};
    let f = Fixture::new();
    let roots = open_migration_destination(&f.destination).unwrap();
    let (data, _) = roots.work_rehome_paths().unwrap();
    let base = PathBuf::from(data);
    let mut visited = Vec::new();
    let outcome = roots.publish_migration_directories(
        MigrationRoot::Data,
        "sites/nested",
        |path, identity, staging| {
            assert!(!base.join(path).exists());
            visited.push(path.to_owned());
            if path == "sites/nested" {
                assert!(base.join("sites").is_dir());
                return Err(ProfileError::CreationFailed);
            }
            persist_migration_directory_intent(&roots, "data", path, identity, staging).unwrap();
            Ok(())
        },
    );
    assert!(outcome.is_err());
    assert_eq!(visited, ["sites", "sites/nested"]);
    assert!(!base.join("sites/nested").exists());
    let intent = migration_directory_intent(&roots, "data", "sites")
        .unwrap()
        .unwrap();
    assert_eq!(
        roots
            .migration_directory_identity_at(MigrationRoot::Data, "sites")
            .unwrap(),
        Some(intent.identity)
    );
    // A subsequent publication must be able to target the held ancestor, too.
    let children = roots
        .publish_migration_directories(
            MigrationRoot::Data,
            "sites/retry/child",
            |path, identity, staging| {
                assert!(!base.join(path).exists());
                persist_migration_directory_intent(&roots, "data", path, identity, staging).unwrap();
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(children.len(), 2);
    for (path, id) in children {
        assert_eq!(
            roots
                .migration_directory_identity_at(MigrationRoot::Data, &path)
                .unwrap(),
            Some(id)
        );
    }
    assert!(!fs::read_dir(&base).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".migration-directory-")
    }));
    f.check_source();
}

#[test]
fn migration_directory_publication_refuses_racing_destination() {
    let f = Fixture::new();
    let roots = crate::ordinary_profile::open_migration_destination(&f.destination).unwrap();
    let (data, _) = roots.work_rehome_paths().unwrap();
    let existing = PathBuf::from(data).join("sites");
    let result =
        roots.publish_migration_directories(MigrationRoot::Data, "sites", |path, identity, staging| {
            persist_migration_directory_intent(&roots, "data", path, identity, staging).unwrap();
            fs::create_dir(&existing).unwrap();
            fs::write(existing.join("keep.txt"), b"unrelated").unwrap();
            Ok(())
        });
    assert!(result.is_err());
    assert_eq!(fs::read(existing.join("keep.txt")).unwrap(), b"unrelated");
    let intent = migration_directory_intent(&roots, "data", "sites")
        .unwrap()
        .unwrap();
    assert_ne!(
        roots
            .migration_directory_identity_at(MigrationRoot::Data, "sites")
            .unwrap(),
        Some(intent.identity)
    );
}

#[test]
fn interrupted_directory_inventory_requires_exact_empty_journaled_stage() {
    let f = Fixture::new();
    f.apply();
    let roots = crate::ordinary_profile::open_existing_migration_profile(&f.destination).unwrap();
    let mut plan: LocalMigrationReceipt =
        serde_json::from_slice(&roots.read_migration_receipt().unwrap()).unwrap();
    plan.files.clear();
    plan.planned_directories = vec![("data".into(), "sites".into())];
    let base = PathBuf::from(roots.work_rehome_paths().unwrap().0);
    let leaf = ".migration-directory-0123456789abcdef0123456789abcdef.tmp";
    let stage = base.join(leaf);
    // Model a process exit after disposition release but before rename.
    fs::create_dir(&stage).unwrap();
    let id = roots.migration_directory_identity_at(MigrationRoot::Data, leaf).unwrap().unwrap();
    persist_migration_directory_intent(&roots, "data", "sites", &id, leaf).unwrap();
    let inspect = |destination: &MigrationDestination| local_migration_batch::verify_interrupted_inventory(&plan, destination);
    assert_eq!(inspect(&roots).unwrap().staged, vec![(0, leaf.to_owned(), id.clone())]);
    fs::write(stage.join("keep"), b"user data").unwrap();
    assert!(inspect(&roots).is_err());
    assert_eq!(fs::read(stage.join("keep")).unwrap(), b"user data");
    // The retained root deliberately denies rename sharing. Simulate
    // replacement between runs while no review holds that root.
    drop(roots);
    fs::rename(&stage, base.join("original")).unwrap();
    fs::create_dir(&stage).unwrap();
    let roots = crate::ordinary_profile::open_existing_migration_profile(&f.destination).unwrap();
    assert!(inspect(&roots).is_err());
    assert!(roots.remove_migration_directory_at(MigrationRoot::Data, leaf, &id).is_err());
    assert!(stage.is_dir());
    drop(roots);
    fs::rename(&stage, base.join("other")).unwrap();
    fs::rename(base.join("original"), &stage).unwrap();
    fs::remove_file(stage.join("keep")).unwrap();
    let roots = crate::ordinary_profile::open_existing_migration_profile(&f.destination).unwrap();
    roots.remove_migration_directory_at(MigrationRoot::Data, leaf, &id).unwrap();
    assert!(inspect(&roots).unwrap() == RollbackInventory::default());
    f.check_source();
}

#[test]
fn migration_directory_process_interruption_preserves_unknown_entries() {
    use crate::ordinary_profile::open_existing_migration_profile;
    const ROOT: &str = "MUSEBENCH_TEST_MIGRATION_DIRECTORY_ROOT";
    const PHASE: &str = "MUSEBENCH_TEST_MIGRATION_DIRECTORY_PHASE";
    if let Some(root) = std::env::var_os(ROOT) {
        // The parent supplies only a disposable fixture destination.
        let destination = PathBuf::from(root);
        let roots = open_existing_migration_profile(&destination).unwrap();
        let phase = std::env::var(PHASE).unwrap();
        let result = roots.publish_migration_directories(MigrationRoot::Data, "sites", |path, identity, staging| {
            if phase == "before-intent" { std::process::exit(73); }
            persist_migration_directory_intent(&roots, "data", path, identity, staging).unwrap();
            if phase == "after-intent" { std::process::exit(73); }
            Ok(())
        });
        result.unwrap();
        if phase == "after-rename" { std::process::exit(73); }
        panic!("unexpected interruption phase");
    }
    for phase in ["before-intent", "after-intent", "after-rename"] {
        let f = Fixture::new();
        f.apply();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["migration_directory_process_interruption_preserves_unknown_entries", "--nocapture"])
            .env(ROOT, &f.destination).env(PHASE, phase).status().unwrap();
        assert_eq!(status.code(), Some(73));
        let roots = open_existing_migration_profile(&f.destination).unwrap();
        let mut plan: LocalMigrationReceipt = serde_json::from_slice(&roots.read_migration_receipt().unwrap()).unwrap();
        plan.files.clear();
        plan.planned_directories = vec![("data".into(), "sites".into())];
        let intent = migration_directory_intent(&roots, "data", "sites").unwrap();
        let inventory = local_migration_batch::verify_interrupted_inventory(&plan, &roots).unwrap();
        let base = PathBuf::from(roots.work_rehome_paths().unwrap().0);
        match phase {
            "before-intent" => {
                assert!(intent.is_none());
                assert!(inventory == RollbackInventory::default());
                assert!(!base.join("sites").exists());
            }
            "after-intent" => {
                let intent = intent.unwrap();
                assert!(intent.staging.is_some());
                assert!(inventory == RollbackInventory::default());
                assert!(!base.join("sites").exists());
            }
            "after-rename" => {
                let intent = intent.unwrap();
                assert_eq!(inventory.directories, vec![(0, intent.identity)]);
                assert!(base.join("sites").is_dir());
                // Once the review is closed, replace the owned directory with user data.
                drop(roots);
                fs::rename(base.join("sites"), base.join("original")).unwrap();
                fs::create_dir(base.join("sites")).unwrap();
                fs::write(base.join("sites/keep"), b"user data").unwrap();
                let reopened = open_existing_migration_profile(&f.destination).unwrap();
                assert!(local_migration_batch::verify_interrupted_inventory(&plan, &reopened).is_err());
                assert!(reopened.remove_migration_directory_at(MigrationRoot::Data, "sites", &migration_directory_intent(&reopened, "data", "sites").unwrap().unwrap().identity).is_err());
                assert_eq!(fs::read(base.join("sites/keep")).unwrap(), b"user data");
            }
            _ => unreachable!(),
        }
        f.check_source();
    }
}

#[test]
fn interrupted_file_inventory_quarantines_partial_modified_and_replaced_files() {
    let f = Fixture::new();
    f.apply();
    let roots = crate::ordinary_profile::open_existing_migration_profile(&f.destination).unwrap();
    let plan: LocalMigrationReceipt =
        serde_json::from_slice(&roots.read_migration_receipt().unwrap()).unwrap();
    let slot = PathBuf::from(roots.work_rehome_paths().unwrap().0).join("meta-chat-pins.json");
    let inspect = |destination: &MigrationDestination| {
        local_migration_batch::verify_interrupted_inventory(&plan, destination)
    };
    let expected = fs::read(&slot).unwrap();
    assert!(!expected.is_empty());
    let inventory = inspect(&roots).unwrap();
    assert_eq!(inventory.files.len(), 1);
    assert_eq!(inventory.files[0].2, expected.len() as u64);

    for length in [0, 1, expected.len() - 1] {
        fs::write(&slot, &expected[..length]).unwrap();
        assert_eq!(inspect(&roots).err().unwrap().0, "PARTIAL_OUTPUT");
        assert_eq!(fs::read(&slot).unwrap(), expected[..length]);
    }
    let mut modified = expected.clone();
    modified[0] ^= 1;
    fs::write(&slot, &modified).unwrap();
    assert_eq!(inspect(&roots).err().unwrap().0, "CONFLICT");
    assert_eq!(fs::read(&slot).unwrap(), modified);
    fs::write(&slot, &expected).unwrap();
    assert!(inspect(&roots).is_ok());

    // Replace the file between reviews, keeping the exact expected bytes.
    drop(roots);
    let original = slot.with_extension("original");
    fs::rename(&slot, &original).unwrap();
    fs::write(&slot, &expected).unwrap();
    let roots = crate::ordinary_profile::open_existing_migration_profile(&f.destination).unwrap();
    assert_eq!(inspect(&roots).err().unwrap().0, "CONFLICT");
    assert_eq!(fs::read(&slot).unwrap(), expected);
    assert_eq!(fs::read(&original).unwrap(), expected);
    f.check_source();
}

#[test]
fn cancelled_multi_part_migration_reopens_and_rolls_back_each_boundary() {
    for cancel_at in 1..=2 {
        let f = Fixture::new();
        let id = "abcdef0123456789abcdef0123456789";
        let prefs_source = f.root.join(format!("MuseBench-Preferences-{id}"));
        let stage = prefs_source.join("stages").join(id);
        fs::create_dir_all(stage.join("data")).unwrap();
        fs::write(prefs_source.join(".storage-owner.lock"), b"").unwrap();
        fs::write(prefs_source.join("migration-fixture.json"),
            br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#).unwrap();
        let prefs = crate::ordinary_profile::OrdinaryAppearance::default();
        let (bytes, manifest) =
            local_migration_preferences::portable_preferences_payload(&prefs, id, &stage, false).unwrap();
        fs::write(stage.join("data/settings-local-storage.json"), &bytes).unwrap();
        fs::write(stage.join("snapshot-manifest.json"), &manifest).unwrap();

        let sources = vec![
            review_local_migration_source(&f.source).unwrap(),
            review_local_migration_source(&prefs_source).unwrap(),
        ];
        let batch = prepare_local_migration_batch(sources, &f.destination).unwrap();
        let mut boundaries = Vec::new();
        let result = batch.commit_with_progress(
            &["personal-pins".into(), "appearance-and-typing".into()],
            |completed, total| {
                boundaries.push((completed, total));
                completed != cancel_at
            },
        );
        assert_eq!(result.err().unwrap().0, "INTERRUPTED");
        assert_eq!(boundaries.len(), cancel_at);
        assert!(boundaries.iter().enumerate().all(|(i, &(n, total))| n == i + 1 && total == 2));
        {
            let reopened = crate::ordinary_profile::open_existing_migration_profile(&f.destination).unwrap();
            let plan: LocalMigrationReceipt =
                serde_json::from_slice(&reopened.read_migration_receipt().unwrap()).unwrap();
            assert_eq!(plan.status, "prepared");
            assert_eq!(plan.parts.len(), 2);
            assert!(!reopened.migration_commit_path().exists());
            assert_eq!(local_migration_batch::verify_interrupted_inventory(&plan, &reopened)
                .unwrap().files.len(), cancel_at);
        }
        let rollback = prepare_local_rollback(&f.destination).unwrap();
        assert_eq!(rollback.remaining_files(), cancel_at);
        rollback.commit().unwrap();
        {
            let reopened = crate::ordinary_profile::open_existing_migration_profile(&f.destination).unwrap();
            verify_migration_profile_ready(&reopened).unwrap();
            let data = PathBuf::from(reopened.work_rehome_paths().unwrap().0);
            assert!(!data.join("meta-chat-pins.json").exists());
            assert!(!data.join("settings-local-storage.json").exists());
        }
        f.check_source();
        assert_eq!(fs::read(stage.join("data/settings-local-storage.json")).unwrap(), bytes);
        assert_eq!(fs::read(stage.join("snapshot-manifest.json")).unwrap(), manifest);
    }
}

#[test]
fn resumed_rollback_rechecks_the_journal_before_removing_any_import() {
    let f = Fixture::new();
    f.apply();
    let journal = f.destination.join("migration-rollback.json");
    let slot = f.destination.join("source-data/meta-chat-pins.json");
    {
        let review = prepare_local_rollback(&f.destination).unwrap();
        let marker = LocalMigrationRollbackReceipt {
            schema_version: 1,
            status: "in-progress".into(),
            source_manifest_sha256: review.receipt.source_manifest_sha256.clone(),
            destination_identity: review.receipt.destination_identity.clone(),
        };
        review.destination.create_migration_rollback(&serde_json::to_vec(&marker).unwrap()).unwrap();
    }
    let valid = fs::read(&journal).unwrap();
    for change in ["wrong-destination", "missing", "writer"] {
        let review = prepare_local_rollback(&f.destination).unwrap();
        assert!(review.rollback_started);
        let mut writer = None;
        match change {
            "wrong-destination" => {
                let mut stale: LocalMigrationRollbackReceipt = serde_json::from_slice(&valid).unwrap();
                stale.destination_identity.push('0');
                fs::write(&journal, serde_json::to_vec(&stale).unwrap()).unwrap();
            }
            "missing" => fs::remove_file(&journal).unwrap(),
            _ => writer = Some(fs::OpenOptions::new().write(true).open(&journal).unwrap()),
        }
        assert!(review.commit().is_err(), "{change}");
        drop(writer);
        assert_eq!(fs::read(&slot).unwrap(), f.pins);
        assert!(!f.destination.join("migration-rollback-complete.json").exists());
        fs::write(&journal, &valid).unwrap();
    }
    prepare_local_rollback(&f.destination).unwrap().commit().unwrap();
    assert!(!slot.exists());
    f.check_source();
}

#[test]
fn rollback_process_exit_before_completion_reopens_without_replaying_deletes() {
    use std::io::Write;
    const CHILD: &str = "MUSEBENCH_ROLLBACK_EXIT_FIXTURE";
    if std::env::var_os(CHILD).is_some() {
        // No input path from the environment. Only operate on our own new fixture.
        let f = Fixture::new();
        f.apply();
        let review = prepare_local_rollback(&f.destination).unwrap();
        commit_local_rollback_observed(review, || {
            for record in ["migration-receipt.json", "migration-commit.json", "migration-rollback.json"] {
                let path = f.destination.join(record);
                assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
                assert!(fs::rename(&path, path.with_extension("moved")).is_err());
            }
            f.check_source();
            println!("\nfixture={}", f.root.file_name().unwrap().to_str().unwrap());
            std::io::stdout().flush().unwrap();
            std::process::exit(74);
        }).unwrap();
        panic!("expected process exit");
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["rollback_process_exit_before_completion_reopens_without_replaying_deletes", "--nocapture"])
        .env(CHILD, "1").output().unwrap();
    assert_eq!(output.status.code(), Some(74), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    let leaf = text.lines().find_map(|line| line.strip_prefix("fixture=")).unwrap();
    let suffix = leaf.strip_prefix("rollback-review-").unwrap();
    assert!(suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()));
    let destination = Fixture::parent().join(leaf).join("profile");
    assert!(!destination.join("source-data/meta-chat-pins.json").exists());
    assert!(!destination.join("migration-rollback-complete.json").exists());
    {
        let roots = crate::ordinary_profile::open_existing_migration_profile(&destination).unwrap();
        assert!(verify_migration_profile_ready(&roots).is_err());
    }
    let resumed = prepare_local_rollback(&destination).unwrap();
    assert!(resumed.rollback_started && !resumed.is_complete());
    assert_eq!(resumed.remaining_files(), 0);
    resumed.commit().unwrap();
    let done = prepare_local_rollback(&destination).unwrap();
    assert!(done.is_complete());
    done.commit().unwrap();
}
