#[test]
fn native_account_login_public_owner_commits_only_after_fresh_account_proof() {
    use super::super::native_billing::*;
    use crate::{
        process::OrdinaryWorker, protection::SecretBytes, windows_services::VerifiedMuseExecutable,
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("login-public-owner").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let owner = NativeBillingOwner::open(profile.clone()).unwrap();
    let initial = owner.review().unwrap();
    let api = owner
        .save_api_key(
            &initial,
            SecretBytes::new(b"fixture-only-key-0001".to_vec()),
            || true,
        )
        .unwrap();
    let before = fs::read(roots.data_dir().join("code-billing.bin")).unwrap();
    let env = roots.cli_environment().unwrap();
    let home = env.home().to_owned();
    drop(env);
    VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let until = || std::time::Instant::now() + std::time::Duration::from_secs(10);
        fs::write(home.join("native-login-proof-api"), b"inert fixture only").unwrap();
        assert!(OrdinaryWorker::login_saved_account(
            profile.clone(),
            &image,
            selection,
            &api,
            until(),
            || true,
            |_| {}
        )
        .is_err());
        assert_eq!(
            fs::read(roots.data_dir().join("code-billing.bin")).unwrap(),
            before
        );
        assert_eq!(
            owner.review().unwrap().snapshot().mode,
            NativeBillingMode::Api
        );
        fs::remove_file(home.join("native-login-proof-api")).unwrap();
        let review = owner.review().unwrap();
        let mut seen = Vec::new();
        let account = OrdinaryWorker::login_saved_account(
            profile.clone(),
            &image,
            selection,
            &review,
            until(),
            || true,
            |progress| seen.push(progress),
        )
        .unwrap();
        assert_eq!(account.snapshot().mode, NativeBillingMode::Account);
        assert!(account.snapshot().has_api_key);
        assert!(seen
            .iter()
            .any(|s| s.user_code.as_deref() == Some("ABCD-1234")));
        let stale = OrdinaryWorker::login_saved_account(
            profile.clone(),
            &image,
            selection,
            &review,
            until(),
            || true,
            |_| {},
        );
        assert!(matches!(stale, Err(NativeBillingError::Stale)));
        let environment = roots.cli_environment().unwrap();
        assert_eq!(environment.provider_api_key(), None);
    });
}
#[test]
fn native_account_login_reservation_blocks_consumers_and_invalidates_prior_review() {
    use super::super::native_billing::*;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("login-reservation").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let owner = NativeBillingOwner::open(profile).unwrap();
    let before = owner.review().unwrap();
    let change = owner.begin(&before, &|| true).unwrap();
    assert!(roots.cli_environment().is_err());
    assert!(matches!(owner.review(), Err(NativeBillingError::Busy)));
    change.invalidate_cli_identity().unwrap();
    drop(change);
    assert!(owner.review().unwrap().snapshot().generation > before.snapshot().generation);
    assert!(matches!(
        owner.begin(&before, &|| true),
        Err(NativeBillingError::Stale)
    ));
    assert!(!roots.data_dir().join("code-billing.bin").exists());
    assert!(roots.cli_environment().is_ok());
}
#[test]
fn native_billing_preserves_payer_secret_generation_and_legacy_bytes() {
    use super::super::native_billing::*;
    use crate::protection::SecretBytes;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("billing-private").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let owner = NativeBillingOwner::open(profile.clone()).unwrap();
    let first = owner.review().unwrap();
    assert_eq!(first.snapshot().mode, NativeBillingMode::Cli);
    assert!(!first.snapshot().has_api_key);
    assert!(matches!(
        owner.select_api(&first, || true),
        Err(NativeBillingError::Invalid)
    ));
    assert!(matches!(
        owner.save_api_key(
            &first,
            SecretBytes::new(b"fixture-only-key-0001".to_vec()),
            || false
        ),
        Err(NativeBillingError::Busy)
    ));
    let saved = owner
        .save_api_key(
            &first,
            SecretBytes::new(b"fixture-only-key-0001".to_vec()),
            || true,
        )
        .unwrap();
    assert_eq!(saved.snapshot().mode, NativeBillingMode::Api);
    assert!(saved.snapshot().has_api_key);
    assert!(!format!("{:?}", saved.snapshot()).contains("fixture-only-key"));
    let record = fs::read(roots.data_dir().join("code-billing.bin")).unwrap();
    assert!(record.starts_with(b"MBSP"));
    assert!(!record
        .windows(b"fixture-only-key-0001".len())
        .any(|v| v == b"fixture-only-key-0001"));
    let environment = roots.cli_environment().unwrap();
    assert_eq!(
        environment.provider_api_key(),
        Some("fixture-only-key-0001")
    );
    assert!(matches!(
        owner.select_api(&saved, || true),
        Err(NativeBillingError::Busy)
    ));
    crate::process::assert_native_billing_provider_scope(&environment);
    crate::process::assert_billing_child_fixture(
        "billing-api-child",
        Some(roots.cli_environment().unwrap()),
    );
    drop(environment);
    assert!(matches!(
        owner.select_api(&first, || true),
        Err(NativeBillingError::Stale)
    ));
    assert!(matches!(
        owner.link_billing(&saved, "foreign/team", || true),
        Err(NativeBillingError::Invalid)
    ));
    assert!(matches!(
        owner.link_billing(&saved, "team-fixture", || false),
        Err(NativeBillingError::Busy)
    ));
    let linked = owner.link_billing(&saved, "team-fixture", || true).unwrap();
    assert_eq!(
        linked.snapshot().billing_account_id.as_deref(),
        Some("team-fixture")
    );
    let changed = owner
        .save_api_key(
            &linked,
            SecretBytes::new(b"fixture-only-key-0002".to_vec()),
            || true,
        )
        .unwrap();
    assert!(changed.snapshot().generation > saved.snapshot().generation);
    assert_eq!(changed.snapshot().billing_account_id, None);
    let backups: Vec<_> = fs::read_dir(roots.data_dir())
        .unwrap()
        .flatten()
        .filter(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with(".native-code-billing-recovery-")
        })
        .collect();
    assert_eq!(backups.len(), 2);
    assert!(backups
        .iter()
        .any(|entry| fs::read(entry.path()).unwrap() == record));
    assert!(!roots
        .data_dir()
        .join(".native-code-billing-pending.json")
        .exists());
    drop((first, saved, linked, changed, owner, roots, profile));
    let profile = Arc::new(
        reopen_inner(
            &fixture.root.join("billing-private"),
            PolicySource::Test(fixture.local.clone(), fixture.roaming.clone()),
        )
        .unwrap(),
    );
    let owner = NativeBillingOwner::open(profile.clone()).unwrap();
    assert!(owner.review().unwrap().snapshot().has_api_key);
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let env = roots.cli_environment().unwrap();
    assert_eq!(env.provider_api_key(), Some("fixture-only-key-0002"));
    drop(env);
    let foreign = b"original-electron-safeStorage-opaque-fixture";
    fs::write(roots.data_dir().join("code-billing.bin"), foreign).unwrap();
    assert!(matches!(owner.review(), Err(NativeBillingError::Legacy)));
    assert!(roots.cli_environment().is_err());
    assert_eq!(
        fs::read(roots.data_dir().join("code-billing.bin")).unwrap(),
        foreign
    );
}

#[test]
fn native_billing_rechecks_original_persisted_activity_before_publication() {
    use super::super::native_billing::*;
    use crate::protection::SecretBytes;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("billing-persisted").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let owner = NativeBillingOwner::open(profile).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let seeded = std::process::Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args([
            "test/fixtures/native-cold-composer.mjs",
            "seed",
            &data,
            &projects,
            "",
            "",
        ])
        .output()
        .unwrap();
    assert!(
        seeded.status.success(),
        "{}",
        String::from_utf8_lossy(&seeded.stderr)
    );
    let review = owner.review().unwrap();
    let db_path = roots.data_dir().join("musebench.sqlite");
    let edit = |sql: &str| {
        let db = rusqlite::Connection::open(&db_path).unwrap();
        db.execute_batch(sql).unwrap();
        db.close().unwrap();
    };
    let save = || {
        owner.save_api_key(
            &review,
            SecretBytes::new(b"fixture-only-key-0003".to_vec()),
            || true,
        )
    };
    edit("UPDATE tasks SET json=json_set(json,'$.goal.driver.armed',json('true'))");
    assert!(matches!(save(), Err(NativeBillingError::Busy)));
    edit("UPDATE tasks SET json=json_remove(json,'$.goal'); UPDATE tasks SET json=json_set(json,'$.promptQueue',json('[{}]'),'$.queuePaused',json('false'))");
    assert!(matches!(save(), Err(NativeBillingError::Busy)));
    edit("UPDATE tasks SET json=json_set(json,'$.queuePaused',json('true')); UPDATE app SET json=json_set(json,'$.runtime.status','running')");
    assert!(matches!(save(), Err(NativeBillingError::Busy)));
    edit("UPDATE app SET json=json_set(json,'$.runtime.status','idle','$.runtime.cleanup','unconfirmed')");
    assert!(matches!(save(), Err(NativeBillingError::Busy)));
    edit("UPDATE app SET json=json_set(json,'$.runtime.cleanup','confirmed')");
    // The state may change after review/reservation and before publication.
    let calls = std::cell::Cell::new(0);
    let raced = owner.save_api_key(
        &review,
        SecretBytes::new(b"fixture-only-key-0003".to_vec()),
        || {
            let n = calls.get();
            calls.set(n + 1);
            if n == 0 {
                edit("UPDATE tasks SET json=json_set(json,'$.goal.driver.armed',json('true'))");
            }
            true
        },
    );
    assert!(matches!(raced, Err(NativeBillingError::Busy)));
    assert!(!roots.data_dir().join("code-billing.bin").exists());
    edit("UPDATE tasks SET json=json_remove(json,'$.goal')");
    assert!(save().is_ok()); // Paused queues do not automatically deliver work.
}
