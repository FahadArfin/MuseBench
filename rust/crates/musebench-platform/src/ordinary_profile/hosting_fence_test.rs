#[test]
fn hosting_fence_profile_records_reopen_and_reject_invalid_files() {
    let fixture = Fixture::new();
    let name = "hosting-fence-records";
    let profile = fixture.create(name).unwrap();
    let identity = profile.hosting_fence_identity().unwrap();
    assert_eq!(profile.hosting_fence_read(0).unwrap(), None);
    assert!(profile.hosting_fence_read_all().unwrap().is_empty());
    assert!(profile.hosting_fence_read(2048).is_err());
    assert!(profile.hosting_fence_create(2048, b"invalid").is_err());
    assert!(profile.hosting_fence_create(0, b"").is_err());
    assert!(profile.hosting_fence_create(0, &vec![0; 16385]).is_err());
    profile.hosting_fence_create(0, b"first").unwrap();
    assert!(profile.hosting_fence_create(0, b"replacement").is_err());
    assert_eq!(profile.hosting_fence_read(0).unwrap().unwrap(), b"first");
    profile.hosting_fence_create(1, b"second").unwrap();
    drop(profile);

    let path = fixture.root.join(name);
    let profile = reopen_inner(
        &path,
        PolicySource::Test(fixture.local.clone(), fixture.roaming.clone()),
    ).unwrap();
    assert_eq!(profile.hosting_fence_identity().unwrap(), identity);
    assert_eq!(profile.hosting_fence_read_all().unwrap(), vec![b"first".to_vec(), b"second".to_vec()]);
    // Simulate offline tampering. An open profile denies changes to its root.
    drop(profile);
    let reopen_records = || reopen_inner(
        &path, PolicySource::Test(fixture.local.clone(), fixture.roaming.clone()),
    ).unwrap();
    let alias = fixture.root.join("hosting-fence-alias");
    fs::hard_link(path.join("hosting-publication-0001.json"), &alias).unwrap();
    let profile = reopen_records();
    assert!(profile.hosting_fence_read(1).is_err());
    drop(profile);
    fs::remove_file(alias).unwrap();
    let profile = reopen_records();
    assert_eq!(profile.hosting_fence_read(1).unwrap().unwrap(), b"second");
    profile.hosting_fence_create(3, b"gap").unwrap();
    assert!(profile.hosting_fence_read_all().is_err());
}


#[test]
fn hosting_fence_pending_reconciles_only_the_exact_remote_receipt_after_reopen() {
    use crate::hosting::fence::{self, FenceError, PublicationAction, PublicationBinding};
    let fixture = Fixture::new();
    let name = "hosting-fence-pending";
    let path = fixture.root.join(name);
    let binding = PublicationBinding {
        account_id: "fixture-account".into(),
        local_site_id: "fixture-local-site".into(),
        site_id: "fixture-remote-site".into(),
        version_id: "1".into(),
        content_sha256: "a".repeat(64),
        action: PublicationAction::Publish,
    };
    let profile = fixture.create(name).unwrap();
    assert!(fence::pending(&profile).unwrap().is_none());
    let review = fence::review(&profile, &binding).unwrap();
    let stale = fence::review(&profile, &binding).unwrap();
    let admitted = review.admit(&profile).unwrap();
    assert!(matches!(stale.admit(&profile), Err(FenceError::Stale)));
    assert!(matches!(fence::review(&profile, &binding), Err(FenceError::Pending)));
    let intent_only = fence::pending(&profile).unwrap().unwrap();
    assert_eq!(intent_only.binding, binding);
    assert!(intent_only.remote_id.is_none());
    assert!(fence::reconcile_confirmed(&profile, &intent_only, "fixture-deploy").is_err());
    admitted.mark_remote_pending(&profile, "fixture-deploy").unwrap();
    drop(profile);

    let reopen = || reopen_inner(
        &path,
        PolicySource::Test(fixture.local.clone(), fixture.roaming.clone()),
    ).unwrap();
    let profile = reopen();
    assert!(matches!(fence::review(&profile, &binding), Err(FenceError::Pending)));
    let pending = fence::pending(&profile).unwrap().unwrap();
    assert_eq!(pending.binding, binding);
    assert_eq!(pending.remote_id.as_deref(), Some("fixture-deploy"));
    assert!(fence::reconcile_confirmed(&profile, &pending, "wrong-deploy").is_err());
    assert_eq!(profile.hosting_fence_read_all().unwrap().len(), 2);
    fence::reconcile_confirmed(&profile, &pending, "fixture-deploy").unwrap();
    assert!(fence::reconcile_confirmed(&profile, &pending, "fixture-deploy").is_err());
    assert!(fence::pending(&profile).unwrap().is_none());
    assert_eq!(profile.hosting_fence_read_all().unwrap().len(), 3);
    // Simulate interruption before any verified provider response. Cold
    // admission stays blocked since no exact remote ID exists to reconcile.
    let interrupted = fence::review(&profile, &binding).unwrap().admit(&profile).unwrap();
    drop(interrupted);
    drop(profile);

    let profile = reopen();
    let pending = fence::pending(&profile).unwrap().unwrap();
    assert_eq!(pending.binding, binding);
    assert!(pending.remote_id.is_none());
    assert!(matches!(fence::review(&profile, &binding), Err(FenceError::Pending)));
    assert!(fence::reconcile_confirmed(&profile, &pending, "fixture-deploy").is_err());
    assert_eq!(profile.hosting_fence_read_all().unwrap().len(), 4);
}
