use musebench_platform::profile::{
    required_data_dir, required_fixture_root, ObservationFile, PilotProfile,
};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let unique = format!(
            "musebench-profile-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        Self(root)
    }
    fn data(&self) -> PathBuf {
        self.0.join("profiles/run")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn missing_data_dir_is_rejected() {
    assert!(required_data_dir(&[]).is_err());
}

#[test]
fn allowlisted_benchmark_writer_is_atomic_and_bounds_observations() {
    let f = Fixture::new();
    let outside = Fixture::new();
    let sentinel = outside.0.join("sentinel");
    fs::write(&sentinel, b"untouched").unwrap();
    fs::hard_link(&sentinel, f.data().join("benchmark-receipt.json")).unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    owner
        .write_observation(ObservationFile::BenchmarkReceipt, br#"{"completed":true}"#)
        .unwrap();
    assert_eq!(
        fs::read(f.data().join("benchmark-receipt.json")).unwrap(),
        br#"{"completed":true}"#
    );
    assert_eq!(fs::read(&sentinel).unwrap(), b"untouched");
    assert!(owner
        .write_observation(
            ObservationFile::BenchmarkReceipt,
            &vec![b'x'; 1024 * 1024 + 1]
        )
        .is_err());
}

#[test]
fn benchmark_plan_reads_only_bounded_fixed_fixture_json() {
    let f = Fixture::new();
    let outside = Fixture::new();
    let path = f.0.join("benchmark-plan.json");
    fs::write(&path, br#"{"schemaVersion":1}"#).unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    assert_eq!(
        owner.read_benchmark_plan(&path).unwrap(),
        br#"{"schemaVersion":1}"#
    );
    let escaped = outside.0.join("benchmark-plan.json");
    fs::write(&escaped, b"outside").unwrap();
    assert!(owner.read_benchmark_plan(&escaped).is_err());
    let wrong = f.0.join("other.json");
    fs::write(&wrong, b"wrong name").unwrap();
    assert!(owner.read_benchmark_plan(&wrong).is_err());
    fs::write(&path, vec![b'x'; 64 * 1024 + 1]).unwrap();
    assert!(owner.read_benchmark_plan(&path).is_err());
    fs::write(&path, [0xff]).unwrap();
    assert!(owner.read_benchmark_plan(&path).is_err());
}

#[test]
fn benchmark_readers_reject_file_links_before_returning_content() {
    let f = Fixture::new();
    let outside = Fixture::new();
    let target = outside.0.join("outside");
    fs::write(&target, b"outside").unwrap();
    let plan = f.0.join("benchmark-plan.json");
    fs::hard_link(&target, &plan).unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    assert!(owner.read_benchmark_plan(&plan).is_err());
    fs::remove_file(&plan).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&target, &plan).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &plan).unwrap();
    assert!(owner.read_benchmark_plan(&plan).is_err());
    fs::remove_file(&plan).unwrap();
    let controller = f.data().join("benchmark-controller.json");
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&target, &controller).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &controller).unwrap();
    assert!(owner.read_benchmark_controller().is_err());
    fs::remove_file(&controller).unwrap();
    fs::write(&controller, br#"{"saved":true}"#).unwrap();
    assert_eq!(
        owner.read_benchmark_controller().unwrap(),
        br#"{"saved":true}"#
    );
    fs::write(&controller, vec![b'x'; 1024 * 1024 + 1]).unwrap();
    assert!(owner.read_benchmark_controller().is_err());
}

#[test]
fn duplicate_or_trailing_data_dir_is_rejected() {
    assert!(required_data_dir(&[
        "--data-dir".into(),
        "C:\\fixture".into(),
        "--data-dir".into()
    ])
    .is_err());
    assert!(required_data_dir(&["--data-dir".into()]).is_err());
    assert_eq!(
        required_data_dir(&["--data-dir".into(), "C:\\fixture".into()]).unwrap(),
        PathBuf::from("C:\\fixture")
    );
}

#[test]
fn fixture_root_requires_exactly_one_flag_with_a_path() {
    assert!(required_fixture_root(&[]).is_err());
    assert!(required_fixture_root(&["--fixture-root".into()]).is_err());
    assert!(required_fixture_root(&["--fixture-root".into(), "--data-dir".into()]).is_err());
    assert!(required_fixture_root(&[
        "--fixture-root".into(),
        "C:\\fixture".into(),
        "--fixture-root".into()
    ])
    .is_err());
    assert_eq!(
        required_fixture_root(&["--fixture-root".into(), "C:\\fixture".into()]).unwrap(),
        PathBuf::from("C:\\fixture")
    );
}

#[test]
fn semantic_snapshot_does_not_follow_preexisting_temporary_file_symlink() {
    let f = Fixture::new();
    let outside = Fixture::new();
    let sentinel = outside.0.join("outside-sentinel");
    fs::write(&sentinel, b"outside symlink target must remain intact").unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&sentinel, f.data().join("pilot-semantics.json.tmp"))
        .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&sentinel, f.data().join("pilot-semantics.json.tmp")).unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    owner.write_semantic_snapshot(br#"{"revision":3}"#).unwrap();
    assert_eq!(
        fs::read(&sentinel).unwrap(),
        b"outside symlink target must remain intact"
    );
    // Remove only the link itself before Fixture's recursive test cleanup.
    fs::remove_file(f.data().join("pilot-semantics.json.tmp")).unwrap();
}

#[test]
fn semantic_snapshot_does_not_follow_preexisting_temporary_hardlink() {
    let f = Fixture::new();
    let outside = Fixture::new();
    let sentinel = outside.0.join("outside-sentinel");
    fs::write(&sentinel, b"outside must remain intact").unwrap();
    fs::hard_link(&sentinel, f.data().join("pilot-semantics.json.tmp")).unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    owner.write_semantic_snapshot(br#"{"revision":1}"#).unwrap();
    assert_eq!(fs::read(&sentinel).unwrap(), b"outside must remain intact");
    assert_eq!(
        fs::read(f.data().join("pilot-semantics.json")).unwrap(),
        br#"{"revision":1}"#
    );
}

#[test]
fn semantic_snapshot_replaces_final_hardlink_without_modifying_its_target() {
    let f = Fixture::new();
    let outside = Fixture::new();
    let sentinel = outside.0.join("outside-sentinel");
    fs::write(&sentinel, b"outside must remain intact").unwrap();
    fs::hard_link(&sentinel, f.data().join("pilot-semantics.json")).unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    owner.write_semantic_snapshot(br#"{"revision":2}"#).unwrap();
    assert_eq!(fs::read(&sentinel).unwrap(), b"outside must remain intact");
    assert_eq!(
        fs::read(f.data().join("pilot-semantics.json")).unwrap(),
        br#"{"revision":2}"#
    );
}

#[test]
fn semantic_snapshot_write_failure_is_returned_without_leaving_temporary_files() {
    let f = Fixture::new();
    fs::create_dir(f.data().join("pilot-semantics.json")).unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    assert!(owner.write_semantic_snapshot(b"failure").is_err());
    assert!(!fs::read_dir(f.data()).unwrap().any(|entry| entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .ends_with(".tmp")));
}

#[test]
fn semantic_snapshot_rejects_final_file_symlink() {
    let f = Fixture::new();
    let outside = Fixture::new();
    let sentinel = outside.0.join("outside-sentinel");
    fs::write(&sentinel, b"outside final symlink target").unwrap();
    let final_path = f.data().join("pilot-semantics.json");
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&sentinel, &final_path).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&sentinel, &final_path).unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    assert!(owner
        .write_semantic_snapshot(b"must not follow link")
        .is_err());
    assert_eq!(
        fs::read(&sentinel).unwrap(),
        b"outside final symlink target"
    );
    fs::remove_file(final_path).unwrap();
}

#[test]
fn semantic_snapshot_revalidates_directory_at_write_boundary() {
    let f = Fixture::new();
    let outside = Fixture::new();
    let sentinel = outside.data().join("pilot-semantics.json");
    fs::write(&sentinel, b"outside directory sentinel").unwrap();
    let mut owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    let redirected = f.0.join("profiles/redirected");
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(outside.data(), &redirected).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.data(), &redirected).unwrap();
    owner.data_dir = redirected.clone();
    let rejected = owner.write_semantic_snapshot(b"must not escape").is_err();
    #[cfg(windows)]
    fs::remove_dir(redirected).unwrap();
    #[cfg(unix)]
    fs::remove_file(redirected).unwrap();
    assert!(rejected);
    assert_eq!(fs::read(sentinel).unwrap(), b"outside directory sentinel");
}

#[test]
fn unmarked_directory_is_rejected() {
    let f = Fixture::new();
    fs::remove_file(f.0.join(".musebench-rust-pilot-fixture.json")).unwrap();
    assert!(PilotProfile::open(&f.0, &f.data()).is_err());
}

#[test]
fn malformed_marker_is_rejected() {
    let f = Fixture::new();
    fs::write(f.0.join(".musebench-rust-pilot-fixture.json"), "{}").unwrap();
    assert!(PilotProfile::open(&f.0, &f.data()).is_err());
}

#[test]
fn escaped_profile_destinations_are_rejected() {
    let f = Fixture::new();
    assert!(PilotProfile::open(&f.0, &std::env::temp_dir()).is_err());
    assert!(PilotProfile::open(&f.0, &f.0).is_err());
}

#[test]
#[ignore]
fn installed_root_child() {
    let base = PathBuf::from(std::env::var_os("MUSEBENCH_TEST_INSTALLED_ROOT").unwrap());
    let root = base.join("MuseBench");
    fs::create_dir_all(root.join("profiles/run")).unwrap();
    fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let error = PilotProfile::open(&root, &root.join("profiles/run")).unwrap_err();
    assert!(
        error.0.contains("installed application profiles"),
        "wrong rejection branch: {error}"
    );
}

#[test]
fn installed_identity_under_synthetic_appdata_is_rejected_by_identity_guard() {
    let f = Fixture::new();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "installed_root_child"])
        .env("MUSEBENCH_TEST_INSTALLED_ROOT", &f.0)
        .env("APPDATA", &f.0)
        .env("LOCALAPPDATA", &f.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn concurrent_owner_is_rejected_and_drop_releases_lease() {
    let f = Fixture::new();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    assert!(PilotProfile::open(&f.0, &f.data()).is_err());
    drop(owner);
    assert!(PilotProfile::open(&f.0, &f.data()).is_ok());
}

#[test]
#[ignore]
fn lease_child() {
    let root = PathBuf::from(std::env::var_os("MUSEBENCH_TEST_LEASE_ROOT").unwrap());
    let _owner = PilotProfile::open(&root, &root.join("profiles/run")).unwrap();
    fs::write(root.join("ready"), b"ready").unwrap();
    std::thread::sleep(Duration::from_secs(30));
}

#[test]
fn stale_owner_after_owned_process_exit_is_recovered() {
    let f = Fixture::new();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "lease_child"])
        .env("MUSEBENCH_TEST_LEASE_ROOT", &f.0)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f.0.join("ready").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let ready = f.0.join("ready").exists();
    let rejected = PilotProfile::open(&f.0, &f.data()).is_err();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(ready, "owned helper did not acquire lease");
    assert!(rejected, "concurrent process must not acquire lease");
    assert!(PilotProfile::open(&f.0, &f.data()).is_ok());
}

#[test]
#[cfg(windows)]
fn junction_ancestor_is_rejected_even_when_target_is_inside_root() {
    let f = Fixture::new();
    let target = Fixture::new();
    for (name, destination) in [("external", target.data()), ("internal", f.data())] {
        let link = f.0.join("profiles").join(name);
        let status = Command::new("cmd.exe")
            .args(["/D", "/C", "mklink", "/J"])
            .arg(link.to_string_lossy().replace('/', "\\"))
            .arg(destination.to_string_lossy().replace('/', "\\"))
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let rejected = PilotProfile::open(&f.0, &link).is_err();
        fs::remove_dir(&link).unwrap();
        assert!(rejected, "junction {name} must be rejected");
    }
}

#[test]
fn prepared_batch_checks_each_member_and_rejects_aliases_and_drift() {
    let f = Fixture::new();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    let mut rows = Vec::new();
    for index in 0..8 {
        let name = format!("row-{index}.json");
        fs::write(f.data().join(&name), index.to_string()).unwrap();
        let hash = owner.hash_continuation_file(&name).unwrap();
        rows.push((name, hash));
    }
    let members: Vec<_> = rows.iter().map(|(name, hash)| (name.as_str(), hash.as_str())).collect();
    owner.verify_continuation_files(&members).unwrap();
    let mut sized: Vec<_> = rows.iter().map(|(name, hash)| (name.clone(), hash.clone(), 1)).collect();
    owner.verify_v3_preparation_files(&sized).unwrap();
    sized[7].2 = 0;
    assert!(owner.verify_v3_preparation_files(&sized).is_err());
    fs::write(f.data().join("row-7.json"), b"changed").unwrap();
    assert!(owner.verify_continuation_files(&members).is_err());
    fs::hard_link(f.data().join("row-0.json"), f.data().join("alias.json")).unwrap();
    assert!(owner.verify_continuation_files(&members[..1]).is_err());
    assert!(owner.verify_continuation_files(&[("../row-0.json", members[0].1)]).is_err());
}

#[test]
fn v3_preparation_slots_are_fixed_and_keep_real_store_graph_in_scope() {
    let f = Fixture::new();
    fs::create_dir(f.data().join("work")).unwrap();
    fs::write(f.data().join("work/manifest.json"), b"{}").unwrap();
    fs::write(f.data().join("continuation-v3-finance-confirmed.json"), b"{}").unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    assert_eq!(owner.pin_v3_preparation_input("continuation-v3-finance-confirmed.json").unwrap().bytes,b"{}");
    assert!(owner.pin_v3_preparation_input("work/manifest.json").is_err());
    assert!(owner.pin_v3_preparation_input("../continuation-v3-finance-confirmed.json").is_err());
    let expected = vec!["work/manifest.json".into()];
    owner.verify_v3_preparation_inventory(&expected).unwrap();
    assert_eq!(owner.hash_v3_preparation_file("work/manifest.json",2).unwrap(),owner.hash_continuation_file("work/manifest.json").unwrap());
    assert!(owner.hash_v3_preparation_file("work/manifest.json",1).is_err());
    assert!(owner.verify_continuation_inventory(&expected).is_err());
    fs::write(f.data().join("work/unrecorded.json"),b"{}").unwrap();
    assert!(owner.verify_v3_preparation_inventory(&expected).is_err());
}
#[test]
fn v3_preparation_never_excludes_a_failed_phase_or_live_source_owner() {
    let f = Fixture::new();fs::write(f.data().join("source.json"), b"{}").unwrap();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    let expected = vec!["source.json".into()];
    for name in ["continuation-v3-reader-failed.json", ".rust-host-owner.json", ".continuation-v3-finance-owner.json", ".rust-profile-owner.json"] {
        fs::write(f.data().join(name), b"{}").unwrap();
        assert!(owner.verify_v3_preparation_inventory(&expected).is_err());
        fs::remove_file(f.data().join(name)).unwrap();
    }
    owner.verify_v3_preparation_inventory(&expected).unwrap();
}
