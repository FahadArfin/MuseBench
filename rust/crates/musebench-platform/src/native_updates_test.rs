use super::*;
use sha2::{Digest, Sha256, Sha512};

#[test]
fn portable_owner_has_no_implicit_update_channel() {
    assert_eq!(
        NativeUpdateOwner::default().status(),
        NativeUpdateStatus::NoConfiguredChannel
    );
    let view = NativeUpdateOwner::default().view(true);
    assert!(view.work_active);
    assert_eq!(view.percent, None);
}

#[test]
fn identity_and_streamed_payload_are_bound_before_readiness() {
    let candidate = Identity::experimental("0.3.0").unwrap();
    let current = Identity::experimental("0.2.338").unwrap();
    let data = b"synthetic final installer bytes";
    let sha256 = format!("{:x}", Sha256::digest(data));
    let sha512 = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        Sha512::digest(data),
    );
    let mut download = Download::new(
        &current,
        &candidate,
        "MuseBench-Native-Experimental-Setup-0.3.0.exe",
        data.len() as u64,
        &sha256,
        &sha512,
    )
    .unwrap();
    assert_eq!(download.push(&data[..5]).unwrap(), 16);
    assert_eq!(download.push(&data[5..]).unwrap(), 100);
    let verified = download.finish().unwrap();
    assert_eq!(verified.sha256(), sha256);
    assert!(verified
        .check_readiness(&[serde_json::json!({"runtime":{"status":"idle","cleanup":"confirmed"}})])
        .is_ok());
    assert!(verified
        .check_readiness(&[serde_json::json!({"runtime":{"pending":true}})])
        .is_err());
    assert!(Download::new(
        &candidate,
        &candidate,
        "MuseBench-Native-Experimental-Setup-0.3.0.exe",
        data.len() as u64,
        &sha256,
        &sha512
    )
    .is_err());
    assert!(Download::new(
        &current,
        &candidate,
        "../MuseBench-Native-Experimental-Setup-0.3.0.exe",
        data.len() as u64,
        &sha256,
        &sha512
    )
    .is_err());
    let mut bad = Download::new(
        &current,
        &candidate,
        "MuseBench-Native-Experimental-Setup-0.3.0.exe",
        data.len() as u64,
        &sha256,
        &sha512,
    )
    .unwrap();
    bad.push(&data[..5]).unwrap();
    assert!(bad.finish().is_err());
}

#[test]
fn original_restart_blockers_match_node_oracle() {
    let out = std::process::Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-update-blockers-original.mjs")
        .output()
        .unwrap();
    assert!(out.status.success());
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    for row in rows {
        assert_eq!(
            update_blocked(&row["state"]),
            row["blocked"].as_bool().unwrap(),
            "{row}"
        );
    }
}

#[test]
fn fixture_staging_rejects_interruption_and_preserves_snapshot_owner() {
    use crate::storage::{FixtureCapability, LeaseMode, ProfileLease};
    use std::{fs, io::Cursor};
    let mut rand = [0u8; 16];
    getrandom::fill(&mut rand).unwrap();
    let suffix = rand.iter().map(|v| format!("{v:02x}")).collect::<String>();
    let root = std::env::temp_dir().join(format!("musebench-update-{suffix}"));
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("migration-fixture.json"),
        br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
    )
    .unwrap();
    let lease = std::sync::Arc::new(
        ProfileLease::acquire(FixtureCapability::open(&root).unwrap(), LeaseMode::Snapshot)
            .unwrap(),
    );
    let mut snapshot = crate::storage::ProfileSnapshotHost::new(lease.clone()).unwrap();
    let current = Identity::experimental("0.2.338").unwrap();
    let next = Identity::experimental("0.3.0").unwrap();
    let bytes = b"synthetic final installer bytes";
    let sha256 = format!("{:x}", Sha256::digest(bytes));
    let sha512 = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        Sha512::digest(bytes),
    );
    let plan = || {
        Download::new(
            &current,
            &next,
            "MuseBench-Native-Experimental-Setup-0.3.0.exe",
            bytes.len() as u64,
            &sha256,
            &sha512,
        )
        .unwrap()
    };
    let stage = lease.new_stage().unwrap();
    assert!(stage_fixture(
        &lease,
        &stage,
        plan(),
        &mut Cursor::new(&bytes[..5]),
        |_| {}
    )
    .is_err());
    assert!(!stage.directory().join("installer.exe").exists());
    drop(stage);
    #[cfg(windows)]
    {
        let stage = lease.new_stage().unwrap();
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = stage_fixture(&lease, &stage, plan(), &mut Cursor::new(bytes), |_| {
                panic!("interrupted")
            });
        }));
        assert!(interrupted.is_err());
        assert!(!stage.directory().join("installer.partial").exists());
    }
    let stage = lease.new_stage().unwrap();
    let mut changed = bytes.to_vec();
    changed[0] ^= 1;
    assert!(stage_fixture(&lease, &stage, plan(), &mut Cursor::new(changed), |_| {}).is_err());
    assert!(!stage.directory().join("installer.exe").exists());
    drop(stage);
    let stage = lease.new_stage().unwrap();
    let result = stage_fixture(&lease, &stage, plan(), &mut Cursor::new(bytes), |_| {}).unwrap();
    assert_eq!(result.version(), "0.3.0");
    assert!(result.verify(&lease, &stage).is_ok());
    #[cfg(windows)]
    assert!(result
        .review_fixture_publisher(&lease, &stage, "Synthetic", &"a".repeat(64))
        .is_err());
    assert!(result.review_rollback(&lease, &stage, &snapshot).is_err());
    snapshot.create_stage(1024 * 1024).unwrap();
    let capture = snapshot.capture().unwrap();
    assert!(capture.issues.is_empty());
    let output = std::process::Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-update-snapshot-original.mjs")
        .arg(serde_json::to_string(&capture).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let manifest = std::str::from_utf8(&output.stdout).unwrap().trim_end();
    let manifest_hash = snapshot.complete(manifest).unwrap();
    drop(
        snapshot
            .update_source_review(&lease)
            .expect("source-authoritative snapshot review"),
    );
    let rollback = result.review_rollback(&lease, &stage, &snapshot).unwrap();
    assert_eq!(rollback.snapshot_manifest_sha256, manifest_hash);
    assert_eq!(rollback.update_sha256, sha256);
    assert!(rollback
        .source_observation()
        .contains("Restore eligibility has not been established"));
    drop(rollback);
    assert!(stage_fixture(&lease, &stage, plan(), &mut Cursor::new(bytes), |_| {}).is_err());
    let other = lease.new_stage().unwrap();
    assert!(result.verify(&lease, &other).is_err());
    drop(other);
    drop(result);
    drop(stage);
    drop(snapshot);
    drop(lease);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
fn windows_trust_rejects_unsigned_fixture_without_contacting_network() {
    let mut rand = [0u8; 16];
    getrandom::fill(&mut rand).unwrap();
    let root = std::env::temp_dir().join(format!(
        "musebench-sig-{}",
        rand.iter().map(|v| format!("{v:02x}")).collect::<String>()
    ));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("fixture.exe");
    std::fs::write(&path, b"unsigned fixture bytes").unwrap();
    let file = std::fs::File::open(&path).unwrap();
    assert!(inspect_signature(&file, &path).is_err());
    drop(file);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn original_native_manifest_and_latest_are_bound_before_fixture_download() {
    let out = std::process::Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-update-original.mjs")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let f: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let bytes = |name: &str| f[name].as_str().unwrap().as_bytes();
    let current = Identity::experimental("0.2.338").unwrap();
    let mut plan =
        review_fixture_offer(&current, bytes("latest"), bytes("native"), bytes("release")).unwrap();
    plan.push(bytes("payload")).unwrap();
    assert_eq!(
        plan.finish().unwrap().sha256(),
        f["sha256"].as_str().unwrap()
    );
    let mut wrong = bytes("latest").to_vec();
    wrong.push(b' ');
    assert!(review_fixture_offer(&current, &wrong, bytes("native"), bytes("release")).is_err());
    let mut native = bytes("native").to_vec();
    native.push(b' ');
    assert!(review_fixture_offer(&current, bytes("latest"), &native, bytes("release")).is_err());
    let mut native: serde_json::Value = serde_json::from_slice(bytes("native")).unwrap();
    native["files"][0]["sha256"] = "0".repeat(64).into();
    let native = serde_json::to_vec(&native).unwrap();
    let mut release: serde_json::Value = serde_json::from_slice(bytes("release")).unwrap();
    let row = release["targets"][0]["files"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|v| v["name"] == "native-manifest.json")
        .unwrap();
    row["size"] = (native.len() as u64).into();
    row["sha256"] = format!("{:x}", Sha256::digest(&native)).into();
    let release = serde_json::to_vec(&release).unwrap();
    assert!(review_fixture_offer(&current, bytes("latest"), &native, &release).is_err());
    let same = Identity::experimental("0.3.0").unwrap();
    assert!(
        review_fixture_offer(&same, bytes("latest"), bytes("native"), bytes("release")).is_err()
    );
}

#[test]
fn original_ready_journal_is_visible_and_corruption_is_not_accepted() {
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).unwrap();
    let root = std::env::temp_dir().join(format!(
        "musebench-update-journal-{}",
        id.iter().map(|v| format!("{v:02x}")).collect::<String>()
    ));
    std::fs::create_dir(&root).unwrap();
    let out = std::process::Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-update-journal-original.mjs")
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let paths: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let source = std::path::Path::new(paths["source"].as_str().unwrap());
    let review = crate::storage::review_migration_snapshot(source).unwrap();
    assert!(
        review.text().contains("Candidate profile recorded"),
        "{}",
        review.text()
    );
    drop(review);
    std::fs::write(paths["journal"].as_str().unwrap(), b"{}").unwrap();
    let review = crate::storage::review_migration_snapshot(source).unwrap();
    assert!(
        review.text().contains("Pointer review blocked"),
        "{}",
        review.text()
    );
    drop(review);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
#[ignore = "requires an embedded signed executable and cached Windows trust"]
fn cached_authenticode_accepts_signed_system_fixture_and_rejects_wrong_identity() {
    use crate::storage::{FixtureCapability, LeaseMode, ProfileLease};
    use std::{fs, io::Cursor};
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).unwrap();
    let root = std::env::temp_dir().join(format!(
        "musebench-update-signed-{}",
        id.iter().map(|v| format!("{v:02x}")).collect::<String>()
    ));
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("migration-fixture.json"),
        br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
    )
    .unwrap();
    let lease =
        ProfileLease::acquire(FixtureCapability::open(&root).unwrap(), LeaseMode::Write).unwrap();
    let current = Identity::experimental("0.2.338").unwrap();
    let next = Identity::experimental("0.3.0").unwrap();
    let mut accepted = None;
    for path in [r"C:\Program Files\nodejs\node.exe"] {
        let Ok(bytes) = fs::read(path) else {
            continue;
        };
        let original = fs::File::open(path).unwrap();
        let original_signed = inspect_signature(&original, std::path::Path::new(path)).is_ok();
        drop(original);
        let sha256 = format!("{:x}", Sha256::digest(&bytes));
        let sha512 = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            Sha512::digest(&bytes),
        );
        let plan = Download::new(
            &current,
            &next,
            "MuseBench-Native-Experimental-Setup-0.3.0.exe",
            bytes.len() as u64,
            &sha256,
            &sha512,
        )
        .unwrap();
        let stage = lease.new_stage().unwrap();
        let staged = stage_fixture(&lease, &stage, plan, &mut Cursor::new(&bytes), |_| {}).unwrap();
        let staged_observation = staged.inspect_signature(&lease, &stage);
        eprintln!(
            "Cached-only source trust: {original_signed}; staged trust: {}",
            staged_observation.is_ok()
        );
        if let Ok(sig) = staged_observation {
            assert!(
                [
                    "Microsoft Windows",
                    "Microsoft Corporation",
                    "OpenJS Foundation",
                    "Node.js Foundation"
                ]
                .contains(&sig.publisher.as_str()),
                "unexpected signer {}",
                sig.publisher
            );
            if path.ends_with(r"nodejs\node.exe") {
                assert_eq!(sig.publisher, "OpenJS Foundation");
                assert_eq!(
                    sig.certificate_sha256,
                    "4ea8727207f2149e4c1b7aeee5362f0bcf6bce58d8183e91f44a4b1c6827604d"
                );
            }
            staged
                .review_fixture_publisher(&lease, &stage, &sig.publisher, &sig.certificate_sha256)
                .unwrap();
            assert!(staged
                .review_fixture_publisher(
                    &lease,
                    &stage,
                    "wrong publisher",
                    &sig.certificate_sha256
                )
                .is_err());
            assert!(staged
                .review_fixture_publisher(&lease, &stage, &sig.publisher, &"0".repeat(64))
                .is_err());
            eprintln!(
                "Cached-only OS trust accepted system signer {:?}, certificate SHA-256 {}",
                sig.publisher, sig.certificate_sha256
            );
            accepted = Some(());
        }
        drop(staged);
        drop(stage);
        if accepted.is_some() {
            break;
        }
    }
    drop(lease);
    fs::remove_dir_all(root).unwrap();
    assert!(
        accepted.is_some(),
        "No tested embedded Windows signature passed cached-only OS trust on this host"
    );
}

#[cfg(windows)]
mod rollback_rotation_fixture {
    use super::*;
    use crate::storage::{FixtureCapability, LeaseMode, ProfileLease};
    use crate::native_updates::journal::{RollbackEvent as Event, RollbackPhase as Phase};
    use std::{fs, path::{Path, PathBuf}};

    // The platform crate does not depend on tempfile. Keep the equivalent
    // local guard restricted to one newly created randomized OS-temp child.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let mut random = [0u8; 16];
            getrandom::fill(&mut random).unwrap();
            let name = format!("musebench-rollback-{}", random.iter()
                .map(|byte| format!("{byte:02x}")).collect::<String>());
            let root = std::env::temp_dir().join(name);
            fs::create_dir(&root).unwrap();
            let owner = Self(root);
            fs::write(owner.0.join("migration-fixture.json"),
                br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#)
                .unwrap();
            owner
        }

        fn lease(&self, existing: bool) -> ProfileLease {
            let fixture = FixtureCapability::open(&self.0).unwrap();
            if existing { ProfileLease::acquire_existing_write(fixture).unwrap() }
            else { ProfileLease::acquire(fixture, LeaseMode::Write).unwrap() }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            // All capabilities are declared after this guard and drop first.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const OLD: &[u8] = b"old synthetic package data";
    const NEW: &[u8] = b"new synthetic package data";
    const OLD_MANIFEST: &[u8] = br#"{"version":"old-fixture"}"#;
    const NEW_MANIFEST: &[u8] = br#"{"version":"new-fixture"}"#;

    fn seed(path: &Path, data: &[u8], manifest: &[u8]) {
        fs::create_dir(path).unwrap();
        fs::create_dir(path.join("bin")).unwrap();
        fs::write(path.join("bin/runtime.dat"), data).unwrap();
        fs::create_dir(path.join("empty")).unwrap();
        fs::write(path.join("package.json"), manifest).unwrap();
    }

    // Construct the expected digest from fixture constants independently of
    // the production tree walker. Empty directories contribute to the digest.
    fn expected_tree(data: &[u8], manifest: &[u8]) -> String {
        let mut hash = Sha256::new();
        hash.update(b"MuseBench experimental package tree v1\0");
        for (path, content) in [
            ("bin", None),
            ("bin/runtime.dat", Some(data)),
            ("empty", None),
            ("package.json", Some(manifest)),
        ] {
            hash.update([if content.is_some() { b'F' } else { b'D' }]);
            hash.update((path.len() as u32).to_le_bytes());
            hash.update(path.as_bytes());
            if let Some(content) = content {
                hash.update((content.len() as u64).to_le_bytes());
                hash.update(Sha256::digest(content));
            }
        }
        format!("{:x}", hash.finalize())
    }

    fn assert_tree(path: &Path, data: &[u8], manifest: &[u8]) {
        assert_eq!(fs::read(path.join("bin/runtime.dat")).unwrap(), data);
        assert_eq!(fs::read(path.join("package.json")).unwrap(), manifest);
        assert!(path.join("empty").is_dir());
        assert_eq!(fs::read_dir(path.join("empty")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(path).unwrap().count(), 3);
    }

    #[test]
    fn real_fixture_rotation_drops_owners_reopens_intents_and_restores() {
        let fixture = TempDir::new();
        let old_digest = expected_tree(OLD, OLD_MANIFEST);
        let new_digest = expected_tree(NEW, NEW_MANIFEST);
        let (stage_id, stage_path, initial, mut latest) = {
            let lease = fixture.lease(false);
            let stage = lease.new_stage().unwrap();
            let base = stage.directory().to_path_buf();
            seed(&base.join("active"), OLD, OLD_MANIFEST);
            seed(&base.join("candidate"), NEW, NEW_MANIFEST);
            assert!(FixtureRollbackFiles::prepare(&lease, &stage, &"0".repeat(64), &new_digest).is_err());
            assert!(!base.join(".rollback-owner.json").exists());
            let mut owner = FixtureRollbackFiles::prepare(&lease, &stage, &old_digest, &new_digest)
                .expect("prepare exact synthetic package trees");
            assert_eq!(owner.journal().phase(), Phase::Prepared);
            let initial = owner.initial_receipt_sha256().to_owned();
            owner.advance(Event::BeginBackup).unwrap();
            assert_eq!(owner.journal().phase(), Phase::BackupIntent);
            // Simulate interrupted process ownership after durable intent and
            // before the native rename. The lease and all native handles drop.
            let latest = owner.latest_receipt_sha256().unwrap();
            (base.file_name().unwrap().to_str().unwrap().to_owned(), base, initial, latest)
        };

        {
            let lease = fixture.lease(true);
            assert!(FixtureRollbackFiles::resume(&lease, &stage_id, &"0".repeat(64), &latest).is_err());
            // The original digest is authentic but is no longer the latest.
            assert!(FixtureRollbackFiles::resume(&lease, &stage_id, &initial, &initial).is_err());
            let mut owner = FixtureRollbackFiles::resume(&lease, &stage_id, &initial, &latest)
                .expect("reopen durable backup intent");
            assert_eq!(owner.journal().phase(), Phase::BackupIntent);
            assert!(!owner.is_fenced());
            assert_tree(&stage_path.join("active"), OLD, OLD_MANIFEST);
            owner.apply_intent().expect("real same-volume backup directory rename");
            // Crash after confirmation, before saving the new external tip.
            drop(owner);
            let mut owner = FixtureRollbackFiles::resume(&lease, &stage_id, &initial, &latest)
                .expect("independently approved intent with one observed confirmation");
            assert!(!owner.is_fenced());
            assert_eq!(owner.journal().phase(), Phase::BackedUp);
            assert!(!stage_path.join("active").exists());
            assert_tree(&stage_path.join("backup"), OLD, OLD_MANIFEST);
            assert_tree(&stage_path.join("candidate"), NEW, NEW_MANIFEST);
            owner.advance(Event::BeginActivation).unwrap();
            assert_eq!(owner.journal().phase(), Phase::ActivationIntent);
            latest = owner.latest_receipt_sha256().unwrap();
            // Simulate the post-effect/pre-confirmation crash boundary
            // without requiring a subprocess or fault injection in production.
            // The target is the verified vacant sibling in this test fixture.
            assert!(!stage_path.join("active").exists());
            fs::rename(stage_path.join("candidate"), stage_path.join("active"))
                .expect("synthetic interruption immediately after directory rename");
        }

        {
            let lease = fixture.lease(true);
            let mut owner = FixtureRollbackFiles::resume(&lease, &stage_id, &initial, &latest)
                .expect("recover observed activation without repeating it");
            assert_eq!(owner.journal().phase(), Phase::Activated);
            assert!(!owner.is_fenced());
            assert_tree(&stage_path.join("active"), NEW, NEW_MANIFEST);
            assert_tree(&stage_path.join("backup"), OLD, OLD_MANIFEST);
            assert!(!stage_path.join("candidate").exists());
            owner.advance(Event::BeginReject).unwrap();
            owner.apply_intent().expect("real same-volume rejection directory rename");
            assert_eq!(owner.journal().phase(), Phase::RejectedCandidate);
            assert!(!stage_path.join("active").exists());
            assert_tree(&stage_path.join("rejected"), NEW, NEW_MANIFEST);
            owner.advance(Event::BeginRestore).unwrap();
            owner.apply_intent().expect("real same-volume restore directory rename");
            assert_eq!(owner.journal().phase(), Phase::Restored);
            assert_tree(&stage_path.join("active"), OLD, OLD_MANIFEST);
            assert_tree(&stage_path.join("rejected"), NEW, NEW_MANIFEST);
            assert!(!stage_path.join("backup").exists());
            assert!(!stage_path.join("candidate").exists());
            latest = owner.latest_receipt_sha256().unwrap();
        }

        let lease = fixture.lease(true);
        let owner = FixtureRollbackFiles::resume(&lease, &stage_id, &initial, &latest)
            .expect("reopen verified terminal rollback receipt chain");
        assert_eq!(owner.journal().phase(), Phase::Restored);
        assert!(!owner.is_fenced());
        assert_tree(&stage_path.join("active"), OLD, OLD_MANIFEST);
        assert_tree(&stage_path.join("rejected"), NEW, NEW_MANIFEST);
    }

    #[test]
    fn real_fixture_rotation_activates_and_commits() {
        let fixture = TempDir::new();
        let lease = fixture.lease(false);
        let stage = lease.new_stage().unwrap();
        let base = stage.directory();
        seed(&base.join("active"), OLD, OLD_MANIFEST);
        seed(&base.join("candidate"), NEW, NEW_MANIFEST);
        let mut owner = FixtureRollbackFiles::prepare(&lease, &stage,
            &expected_tree(OLD, OLD_MANIFEST), &expected_tree(NEW, NEW_MANIFEST)).unwrap();
        owner.advance(Event::BeginBackup).unwrap();
        owner.apply_intent().expect("real same-volume backup directory rename");
        owner.advance(Event::BeginActivation).unwrap();
        owner.apply_intent().expect("real same-volume candidate directory rename");
        assert_eq!(owner.journal().phase(), Phase::Activated);
        assert_tree(&base.join("active"), NEW, NEW_MANIFEST);
        assert_tree(&base.join("backup"), OLD, OLD_MANIFEST);
        assert!(!base.join("candidate").exists());
        owner.advance(Event::Commit).unwrap();
        assert_eq!(owner.journal().phase(), Phase::Committed);
        assert_tree(&base.join("active"), NEW, NEW_MANIFEST);
        assert_tree(&base.join("backup"), OLD, OLD_MANIFEST);
    }

    // Independent admission is retained beside the stage, rather than read
    // from the stage-local journal which an interrupted writer could replace.
    fn anchor_path(stage: &Path, stage_id: &str, sequence: u8) -> PathBuf {
        stage.parent().unwrap().join(format!(".rollback-anchor-{stage_id}"))
            .join(format!("anchor-{sequence:020}.bin"))
    }

    #[test]
    fn real_fixture_rollback_anchor_reopens_without_caller_digests_and_confirms_observed_effect() {
        let fixture = TempDir::new();
        let (stage_id, stage_path, initial, backup_intent) = {
            let lease = fixture.lease(false);
            let stage = lease.new_stage().unwrap();
            let base = stage.directory().to_path_buf();
            let stage_id = base.file_name().unwrap().to_str().unwrap().to_owned();
            seed(&base.join("active"), OLD, OLD_MANIFEST);
            seed(&base.join("candidate"), NEW, NEW_MANIFEST);
            let mut owner = FixtureRollbackFiles::prepare(&lease, &stage,
                &expected_tree(OLD, OLD_MANIFEST), &expected_tree(NEW, NEW_MANIFEST)).unwrap();
            let initial = owner.initial_receipt_sha256().to_owned();
            assert!(anchor_path(&base, &stage_id, 0).is_file());
            owner.advance(Event::BeginBackup).unwrap();
            let backup_intent = owner.latest_receipt_sha256().unwrap();
            assert!(anchor_path(&base, &stage_id, 1).is_file());
            (stage_id, base, initial, backup_intent)
        };

        {
            let lease = fixture.lease(true);
            let mut owner = FixtureRollbackFiles::resume_anchored(&lease, &stage_id)
                .expect("cold admission from independently retained protected anchor");
            assert_eq!(owner.initial_receipt_sha256(), initial);
            assert_eq!(owner.latest_receipt_sha256().unwrap(), backup_intent);
            assert_eq!(owner.journal().phase(), Phase::BackupIntent);
            assert!(!owner.is_fenced());
            assert_tree(&stage_path.join("active"), OLD, OLD_MANIFEST);
            owner.apply_intent().unwrap();
            assert_eq!(owner.journal().phase(), Phase::BackedUp);
            assert!(anchor_path(&stage_path, &stage_id, 2).is_file());
            owner.advance(Event::BeginActivation).unwrap();
            assert!(anchor_path(&stage_path, &stage_id, 3).is_file());
        }
        // Simulate interruption after the exact approved rename but before
        // confirmation. The trusted intent is already anchored, so reopening
        // can confirm the observed effect without repeating the rename.
        assert!(!stage_path.join("active").exists());
        fs::rename(stage_path.join("candidate"), stage_path.join("active")).unwrap();

        let lease = fixture.lease(true);
        let owner = FixtureRollbackFiles::resume_anchored(&lease, &stage_id)
            .expect("reconcile exact anchored intent after the observed effect");
        assert_eq!(owner.journal().phase(), Phase::Activated);
        assert!(!owner.is_fenced());
        assert_eq!(owner.initial_receipt_sha256(), initial);
        assert!(anchor_path(&stage_path, &stage_id, 4).is_file());
        assert_tree(&stage_path.join("active"), NEW, NEW_MANIFEST);
        assert_tree(&stage_path.join("backup"), OLD, OLD_MANIFEST);
        assert!(!stage_path.join("candidate").exists());
    }

    #[test]
    fn real_fixture_rollback_anchor_rejects_tampered_missing_truncated_and_extra_records() {
        for corruption in ["tampered", "missing", "truncated", "extra"] {
            let fixture = TempDir::new();
            let (stage_id, stage_path) = {
                let lease = fixture.lease(false);
                let stage = lease.new_stage().unwrap();
                let base = stage.directory().to_path_buf();
                let stage_id = base.file_name().unwrap().to_str().unwrap().to_owned();
                seed(&base.join("active"), OLD, OLD_MANIFEST);
                seed(&base.join("candidate"), NEW, NEW_MANIFEST);
                let mut owner = FixtureRollbackFiles::prepare(&lease, &stage,
                    &expected_tree(OLD, OLD_MANIFEST), &expected_tree(NEW, NEW_MANIFEST)).unwrap();
                owner.advance(Event::BeginBackup).unwrap();
                assert_eq!(owner.journal().phase(), Phase::BackupIntent);
                (stage_id, base)
            };
            let tip = anchor_path(&stage_path, &stage_id, 1);
            let encrypted = fs::read(&tip).unwrap();
            assert!(encrypted.len() > 8);
            match corruption {
                "tampered" => {
                    let mut changed = encrypted;
                    let last = changed.len() - 1;
                    changed[last] ^= 1;
                    fs::write(&tip, changed).unwrap();
                }
                "missing" => fs::remove_file(&tip).unwrap(),
                "truncated" => fs::write(&tip, &encrypted[..encrypted.len() / 2]).unwrap(),
                "extra" => fs::write(anchor_path(&stage_path, &stage_id, 9), b"foreign record").unwrap(),
                _ => unreachable!(),
            }

            let lease = fixture.lease(true);
            assert!(FixtureRollbackFiles::resume_anchored(&lease, &stage_id).is_err(), "{corruption}");
            assert_tree(&stage_path.join("active"), OLD, OLD_MANIFEST);
            assert_tree(&stage_path.join("candidate"), NEW, NEW_MANIFEST);
            assert!(!stage_path.join("backup").exists());
            assert!(!stage_path.join("rejected").exists());
        }
    }

    #[test]
    fn real_fixture_rollback_anchor_refuses_valid_but_unapproved_stage_intent() {
        use crate::native_updates::journal::ObservedState;

        let fixture = TempDir::new();
        let (stage_id, stage_path, forged) = {
            let lease = fixture.lease(false);
            let stage = lease.new_stage().unwrap();
            let base = stage.directory().to_path_buf();
            let stage_id = base.file_name().unwrap().to_str().unwrap().to_owned();
            seed(&base.join("active"), OLD, OLD_MANIFEST);
            seed(&base.join("candidate"), NEW, NEW_MANIFEST);
            let owner = FixtureRollbackFiles::prepare(&lease, &stage,
                &expected_tree(OLD, OLD_MANIFEST), &expected_tree(NEW, NEW_MANIFEST)).unwrap();
            let binding = owner.journal().binding();
            let observed = ObservedState {
                active: Some(binding.original.clone()),
                candidate: Some(binding.candidate.clone()),
                backup: None,
                rejected: None,
            };
            // A valid successor can be encoded from the public journal chain,
            // but the operator did not approve it or create its protected anchor.
            let forged = owner.journal().transition(Event::BeginBackup, &observed).unwrap();
            (stage_id, base, forged)
        };
        assert_eq!(forged.phase(), Phase::BackupIntent);
        assert_eq!(forged.sequence(), 1);
        assert!(!anchor_path(&stage_path, &stage_id, 1).exists());
        fs::write(stage_path.join(format!("rollback-{:020}.json", forged.sequence())),
            forged.encode().unwrap()).unwrap();

        let lease = fixture.lease(true);
        assert!(FixtureRollbackFiles::resume_anchored(&lease, &stage_id).is_err());
        assert!(!anchor_path(&stage_path, &stage_id, 1).exists());
        assert_tree(&stage_path.join("active"), OLD, OLD_MANIFEST);
        assert_tree(&stage_path.join("candidate"), NEW, NEW_MANIFEST);
        assert!(!stage_path.join("backup").exists());
        assert!(!stage_path.join("rejected").exists());
    }

    const OLD_UNINSTALLER: &[u8] = b"old synthetic uninstaller (inert)";
    const NEW_UNINSTALLER: &[u8] = b"new synthetic uninstaller (inert)";

    fn seed_metadata_tree(path: &Path, data: &[u8], manifest: &[u8], uninstaller: &[u8]) {
        seed(path, data, manifest);
        fs::write(path.join("Uninstall.exe"), uninstaller).unwrap();
    }

    fn metadata_tree_digest(data: &[u8], manifest: &[u8], uninstaller: &[u8]) -> String {
        let mut hash = Sha256::new();
        hash.update(b"MuseBench experimental package tree v1\0");
        // Windows fixture traversal sorts exact relative names by ordinal
        // string comparison. The root uninstaller precedes the lowercase bin.
        for (path, content) in [
            ("Uninstall.exe", Some(uninstaller)),
            ("bin", None),
            ("bin/runtime.dat", Some(data)),
            ("empty", None),
            ("package.json", Some(manifest)),
        ] {
            hash.update([if content.is_some() { b'F' } else { b'D' }]);
            hash.update((path.len() as u32).to_le_bytes());
            hash.update(path.as_bytes());
            if let Some(content) = content {
                hash.update((content.len() as u64).to_le_bytes());
                hash.update(Sha256::digest(content));
            }
        }
        format!("{:x}", hash.finalize())
    }

    fn assert_metadata_tree(path: &Path, data: &[u8], manifest: &[u8], uninstaller: &[u8]) {
        assert_eq!(fs::read(path.join("Uninstall.exe")).unwrap(), uninstaller);
        assert_eq!(fs::read(path.join("bin/runtime.dat")).unwrap(), data);
        assert_eq!(fs::read(path.join("package.json")).unwrap(), manifest);
        assert!(path.join("empty").is_dir());
        assert_eq!(fs::read_dir(path.join("empty")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(path).unwrap().count(), 4);
    }

    fn synthetic_registry(version: &str) -> crate::native_updates::journal::FixtureRegistryValues {
        crate::native_updates::journal::FixtureRegistryValues {
            display_name: "MuseBench Native Experimental".into(),
            display_version: version.into(),
            uninstall_string: r#""C:\Synthetic fixture\AppData\Local\Programs\MuseBench Native Experimental\Uninstall.exe""#.into(),
        }
    }

    fn metadata_fixture() -> crate::native_updates::journal::FixtureRollbackMetadata {
        crate::native_updates::journal::FixtureRollbackMetadata {
            original_registry: Some(synthetic_registry("0.2.338")),
            candidate_registry: synthetic_registry("0.3.0"),
            original_uninstaller_sha256: format!("{:x}", Sha256::digest(OLD_UNINSTALLER)),
            candidate_uninstaller_sha256: format!("{:x}", Sha256::digest(NEW_UNINSTALLER)),
        }
    }

    #[test]
    fn real_fixture_rotation_binds_synthetic_registry_and_uninstaller_before_cold_commit() {
        let fixture = TempDir::new();
        let metadata = metadata_fixture();
        let original = metadata.original_registry.clone();
        let candidate = Some(metadata.candidate_registry.clone());
        // These are independently supplied synthetic values only. No test
        // queries, writes or executes an actual registration or uninstaller.
        let foreign = Some(synthetic_registry("0.4.0"));
        let (stage_id, stage_path) = {
            let lease = fixture.lease(false);
            let stage = lease.new_stage().unwrap();
            let base = stage.directory().to_path_buf();
            let stage_id = base.file_name().unwrap().to_str().unwrap().to_owned();
            seed_metadata_tree(&base.join("active"), OLD, OLD_MANIFEST, OLD_UNINSTALLER);
            seed_metadata_tree(&base.join("candidate"), NEW, NEW_MANIFEST, NEW_UNINSTALLER);
            let old_tree = metadata_tree_digest(OLD, OLD_MANIFEST, OLD_UNINSTALLER);
            let new_tree = metadata_tree_digest(NEW, NEW_MANIFEST, NEW_UNINSTALLER);
            let mut wrong = metadata.clone();
            wrong.candidate_uninstaller_sha256 = "0".repeat(64);
            assert!(FixtureRollbackFiles::prepare_with_metadata(&lease, &stage,
                &old_tree, &new_tree, wrong, &original).is_err());
            let mut wrong = metadata.clone();
            // Both strings have the experimental installer suffix, but a
            // version change cannot switch to another installation directory.
            wrong.candidate_registry.uninstall_string =
                r#""D:\Synthetic fixture\AppData\Local\Programs\MuseBench Native Experimental\Uninstall.exe""#.into();
            assert!(FixtureRollbackFiles::prepare_with_metadata(&lease, &stage,
                &old_tree, &new_tree, wrong, &original).is_err());
            let mut wrong = metadata.clone();
            wrong.candidate_registry.uninstall_string = r#""C:\Other program\Uninstall.exe""#.into();
            wrong.original_registry.as_mut().unwrap().uninstall_string = wrong.candidate_registry.uninstall_string.clone();
            let wrong_original = wrong.original_registry.clone();
            assert!(FixtureRollbackFiles::prepare_with_metadata(&lease, &stage,
                &old_tree, &new_tree, wrong, &wrong_original).is_err());
            assert!(FixtureRollbackFiles::prepare_with_metadata(&lease, &stage,
                &old_tree, &new_tree, metadata.clone(), &foreign).is_err());
            assert!(!base.join(".rollback-owner.json").exists());
            let mut owner = FixtureRollbackFiles::prepare_with_metadata(&lease, &stage,
                &old_tree, &new_tree, metadata.clone(), &original).unwrap();
            assert_eq!(owner.journal().metadata(), Some(&metadata));
            owner.advance_with_metadata(Event::BeginBackup, &original).unwrap();
            owner.apply_intent_with_metadata(&original).unwrap();
            owner.advance_with_metadata(Event::BeginActivation, &original).unwrap();
            assert_eq!(owner.journal().phase(), Phase::ActivationIntent);
            (stage_id, base)
        };
        fs::rename(stage_path.join("candidate"), stage_path.join("active")).unwrap();

        let lease = fixture.lease(true);
        assert!(FixtureRollbackFiles::resume_anchored(&lease, &stage_id).is_err());
        assert!(FixtureRollbackFiles::resume_anchored_with_metadata(&lease, &stage_id, &foreign).is_err());
        let mut owner = FixtureRollbackFiles::resume_anchored_with_metadata(&lease, &stage_id, &original)
            .expect("exact original registry alongside the interrupted approved payload move");
        assert_eq!(owner.journal().phase(), Phase::Activated);
        assert_eq!(owner.journal().metadata(), Some(&metadata));
        assert_metadata_tree(&stage_path.join("active"), NEW, NEW_MANIFEST, NEW_UNINSTALLER);
        assert_metadata_tree(&stage_path.join("backup"), OLD, OLD_MANIFEST, OLD_UNINSTALLER);
        // The independently observed synthetic registry now reports the
        // candidate image, before accepting the durable commit.
        owner.advance_with_metadata(Event::Commit, &candidate).unwrap();
        assert_eq!(owner.journal().phase(), Phase::Committed);
        assert_metadata_tree(&stage_path.join("active"), NEW, NEW_MANIFEST, NEW_UNINSTALLER);
        assert_metadata_tree(&stage_path.join("backup"), OLD, OLD_MANIFEST, OLD_UNINSTALLER);
    }

    #[test]
    fn real_fixture_rotation_restores_only_after_original_synthetic_registry_is_observed() {
        let fixture = TempDir::new();
        let metadata = metadata_fixture();
        let original = metadata.original_registry.clone();
        let candidate = Some(metadata.candidate_registry.clone());
        let lease = fixture.lease(false);
        let stage = lease.new_stage().unwrap();
        let base = stage.directory();
        seed_metadata_tree(&base.join("active"), OLD, OLD_MANIFEST, OLD_UNINSTALLER);
        seed_metadata_tree(&base.join("candidate"), NEW, NEW_MANIFEST, NEW_UNINSTALLER);
        let mut owner = FixtureRollbackFiles::prepare_with_metadata(&lease, &stage,
            &metadata_tree_digest(OLD, OLD_MANIFEST, OLD_UNINSTALLER),
            &metadata_tree_digest(NEW, NEW_MANIFEST, NEW_UNINSTALLER),
            metadata.clone(), &original).unwrap();
        owner.advance_with_metadata(Event::BeginBackup, &original).unwrap();
        owner.apply_intent_with_metadata(&original).unwrap();
        owner.advance_with_metadata(Event::BeginActivation, &original).unwrap();
        owner.apply_intent_with_metadata(&original).unwrap();
        owner.advance_with_metadata(Event::BeginReject, &candidate).unwrap();
        owner.apply_intent_with_metadata(&candidate).unwrap();
        assert_eq!(owner.journal().phase(), Phase::RejectedCandidate);
        assert_metadata_tree(&base.join("rejected"), NEW, NEW_MANIFEST, NEW_UNINSTALLER);
        assert!(!base.join("active").exists());
        // No registry effect is performed here. The caller supplies the exact
        // synthetic original postimage before the approved restore move.
        owner.advance_with_metadata(Event::BeginRestore, &original).unwrap();
        owner.apply_intent_with_metadata(&original).unwrap();
        assert_eq!(owner.journal().phase(), Phase::Restored);
        assert_eq!(owner.journal().metadata(), Some(&metadata));
        assert_metadata_tree(&base.join("active"), OLD, OLD_MANIFEST, OLD_UNINSTALLER);
        assert_metadata_tree(&base.join("rejected"), NEW, NEW_MANIFEST, NEW_UNINSTALLER);
        assert!(!base.join("backup").exists());
    }

    #[test]
    fn real_fixture_rotation_fences_changed_payload_after_interruption() {
        let fixture = TempDir::new();
        let (stage_id, stage_path, initial, latest) = {
            let lease = fixture.lease(false);
            let stage = lease.new_stage().unwrap();
            let base = stage.directory().to_path_buf();
            seed(&base.join("active"), OLD, OLD_MANIFEST);
            seed(&base.join("candidate"), NEW, NEW_MANIFEST);
            let mut owner = FixtureRollbackFiles::prepare(&lease, &stage,
                &expected_tree(OLD, OLD_MANIFEST), &expected_tree(NEW, NEW_MANIFEST)).unwrap();
            let initial = owner.initial_receipt_sha256().to_owned();
            owner.advance(Event::BeginBackup).unwrap();
            let latest = owner.latest_receipt_sha256().unwrap();
            (base.file_name().unwrap().to_str().unwrap().to_owned(), base, initial, latest)
        };
        let changed = b"foreign edited synthetic package";
        fs::write(stage_path.join("active/bin/runtime.dat"), changed).unwrap();

        let lease = fixture.lease(true);
        let mut owner = FixtureRollbackFiles::resume(&lease, &stage_id, &initial, &latest)
            .expect("inspect durable fence for incompatible observed layout");
        assert!(owner.is_fenced());
        assert_eq!(owner.journal().phase(), Phase::Fenced);
        assert!(owner.apply_intent().is_err());
        assert_tree(&stage_path.join("active"), changed, OLD_MANIFEST);
        assert_tree(&stage_path.join("candidate"), NEW, NEW_MANIFEST);
        assert!(!stage_path.join("backup").exists());
        assert!(!stage_path.join("rejected").exists());
    }
}
