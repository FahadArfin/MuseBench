//! Actual original OwnedHost fixture handoff; not authenticated bootstrap.
use super::*;
use std::{fs, path::Path, sync::Arc};

#[test]
fn original_owned_channel_survives_refusal_then_drives_host_actor_and_normal_join() {
    let root = std::env::temp_dir().join(format!(
        "muse-owned-adopt-{}-{}",
        std::process::id(),
        crate::app_control::now_ms()
    ));
    fs::create_dir_all(root.join("profiles/run")).unwrap();
    fs::create_dir(root.join("project")).unwrap();
    fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap();
    let generation = "owned-adopt-fixture";
    let host = OwnedHost::launch_protocol2_fixture(
        profile.clone(),
        HostLaunch {
            node_exe: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
            helper_exe: repo.join("native/bin/MuseBenchJob.exe"),
            working_dir: repo.clone(),
            host_script: repo.join("src/compat/rust-host.mjs"),
            generation: generation.into(),
            timeout: Some(Duration::from_secs(30)),
        },
    )
    .expect("the original actual owned fixture must launch");
    let deadline = Instant::now() + Duration::from_secs(15);
    let owner_path = root.join("profiles/run/.rust-host-owner.json");
    let original_record = loop {
        if let Ok(bytes) = fs::read(&owner_path) {
            if serde_json::from_slice::<Value>(&bytes).is_ok() {
                break bytes;
            }
        }
        assert!(
            Instant::now() < deadline,
            "original child must establish its own record"
        );
        thread::sleep(Duration::from_millis(5));
    };
    let (wrong_control, _wrong_requests) = crate::app_control::channel("wrong-generation".into());
    let host = match HostOwner::adopt_owned_for_test(host, generation.into(), wrong_control) {
        Err((HostError::Rejected, host)) => host,
        Err((_error, host)) => {
            std::mem::forget(host);
            panic!("mismatched control must be rejected while retaining the original owned host")
        }
        Ok(_owner) => panic!("mismatched control must not start the actor"),
    };
    assert!(
        fs::read(&owner_path).is_ok_and(|bytes| bytes == original_record),
        "refusal retains the same original child record"
    );
    assert!(
        PilotProfile::open(&root, &root.join("profiles/run")).is_err(),
        "same original profile remains locked"
    );
    let (control, requests) = crate::app_control::channel(generation.into());
    let mut actor = match HostOwner::adopt_owned_for_test(host, generation.into(), control) {
        Ok(owner) => owner,
        Err((_error, host)) => {
            std::mem::forget(host);
            panic!("actual original owned channel must be accepted")
        }
    };
    let handle = actor.handle.clone();
    while !handle.is_ready() {
        assert!(
            !handle.is_closed(),
            "original source actor must remain live"
        );
        assert!(
            Instant::now() < deadline,
            "actual actor handshake must settle"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        fs::read(&owner_path).is_ok_and(|bytes| bytes == original_record),
        "handoff must not replace the original child record"
    );
    let ticket = loop {
        if let Ok(ticket) = handle.submit(CodeOperation::CodeSnapshot(CodeSnapshotParams {})) {
            break ticket;
        }
        assert!(
            Instant::now() < deadline,
            "actual Code request admission must settle"
        );
        thread::sleep(Duration::from_millis(5));
    };
    loop {
        if let Some(result) = handle.take_response(&ticket) {
            assert!(
                result.is_ok(),
                "actual original child must answer the Code request"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "actual Code response must settle"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        actor.shutdown().fully_confirmed(),
        "original child must exit normally and join"
    );
    drop(actor);
    drop(handle);
    drop(requests);
    drop(profile);
    assert!(
        PilotProfile::open(&root, &root.join("profiles/run")).is_ok(),
        "normal join releases the original profile"
    );
}

#[test]
fn poisoned_control_returns_exact_original_owned_host_for_later_valid_adoption() {
    let root = std::env::temp_dir().join(format!(
        "muse-owned-poison-{}-{}",
        std::process::id(),
        crate::app_control::now_ms()
    ));
    fs::create_dir_all(root.join("profiles/run")).unwrap();
    fs::create_dir(root.join("project")).unwrap();
    fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap();
    let generation = "owned-poison-fixture";
    let host = OwnedHost::launch_protocol2_fixture(
        profile.clone(),
        HostLaunch {
            node_exe: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
            helper_exe: repo.join("native/bin/MuseBenchJob.exe"),
            working_dir: repo.clone(),
            host_script: repo.join("src/compat/rust-host.mjs"),
            generation: generation.into(),
            timeout: Some(Duration::from_secs(30)),
        },
    )
    .expect("actual original fixture host");
    let (bad_control, _bad_requests) = crate::app_control::channel(generation.into());
    bad_control.poison_for_owned_handoff_test();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        HostOwner::adopt_owned_for_test(host, generation.into(), bad_control)
    }));
    let host = match result {
        Ok(Err((_, host))) => host,
        Ok(Ok(_)) => panic!("poisoned control must not admit an actor"),
        Err(_) => panic!("poisoned control must return the original owner rather than unwind"),
    };
    assert!(
        PilotProfile::open(&root, &root.join("profiles/run")).is_err(),
        "original profile remains held"
    );
    let (control, requests) = crate::app_control::channel(generation.into());
    let mut actor = match HostOwner::adopt_owned_for_test(host, generation.into(), control) {
        Ok(owner) => owner,
        Err((_, host)) => {
            std::mem::forget(host);
            panic!("the retained original host must remain adoptable")
        }
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    while !actor.handle.is_ready() {
        assert!(!actor.handle.is_closed());
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        actor.shutdown().fully_confirmed(),
        "the original owned child joins normally"
    );
    drop(actor);
    drop(requests);
    drop(profile);
    assert!(PilotProfile::open(&root, &root.join("profiles/run")).is_ok());
}
#[test]
fn adopted_actor_panic_keeps_entire_original_host_and_helper_handle_retained() {
    let root = std::env::temp_dir().join(format!(
        "muse-owned-panic-{}-{}",
        std::process::id(),
        crate::app_control::now_ms()
    ));
    fs::create_dir_all(root.join("profiles/run")).unwrap();
    fs::create_dir(root.join("project")).unwrap();
    fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let profile = Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap());
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap();
    let generation = "owned-panic-fixture";
    let host = OwnedHost::launch_protocol2_fixture(
        profile.clone(),
        HostLaunch {
            node_exe: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
            helper_exe: repo.join("native/bin/MuseBenchJob.exe"),
            working_dir: repo.clone(),
            host_script: repo.join("src/compat/rust-host.mjs"),
            generation: generation.into(),
            timeout: Some(Duration::from_secs(30)),
        },
    )
    .expect("actual original owned fixture");
    let holder = Arc::new(Mutex::new(Some(host)));
    let (control, _requests) = crate::app_control::channel(generation.into());
    let mut actor =
        match HostOwner::adopt_owned_panicking_for_test(holder.clone(), generation.into(), control)
        {
            Ok(owner) => owner,
            Err((_, host)) => {
                std::mem::forget(host);
                panic!("actual original host must be admitted")
            }
        };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match actor.try_join_final() {
            Err(_) => break,
            Ok(Some(_)) => panic!("actor panic must never become a clean join"),
            Ok(None) => {}
        }
        assert!(
            Instant::now() < deadline,
            "actual panic and join must settle"
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert!(actor.try_join_final().is_err(), "failed join stays failed");
    {
        let mut held = holder.lock().unwrap();
        let original = held
            .as_mut()
            .expect("the full original OwnedHost remains retained after actor panic");
        let _running_or_signaled = original
            .retained_helper_is_running()
            .expect("original retained helper handle status must remain inspectable");
    }
    drop(actor);
    let _running_or_signaled = holder
        .lock()
        .unwrap()
        .as_mut()
        .expect("full host survives failed owner teardown")
        .retained_helper_is_running()
        .expect("same retained helper handle remains inspectable");
    std::mem::forget(holder); // Deliberately retain unknown ownership until supervised process exit.
    drop(profile);
    assert!(
        PilotProfile::open(&root, &root.join("profiles/run")).is_err(),
        "unknown original ownership keeps the profile fenced"
    );
}
