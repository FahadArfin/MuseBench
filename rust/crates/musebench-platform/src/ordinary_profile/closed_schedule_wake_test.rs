// Use the same disposable original-controller oracle as the private window journey.
// The tests below need neither a window nor a provider. Keep their profiles outside
// the checkout when Cargo uses an external target directory.
fn schedule_target() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    assert_eq!(exe.parent().unwrap().file_name().unwrap(), "deps");
    exe.ancestors().nth(3).unwrap().to_owned()
}

fn schedule_fixture() -> Fixture {
    let target = schedule_target();
    let base = target.join("private-window-proofs");
    fs::create_dir_all(&base).unwrap();
    assert_eq!(
        base.canonicalize().unwrap(),
        target.canonicalize().unwrap().join("private-window-proofs")
    );
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).unwrap();
    let root = base.join(format!("schedule-{:032x}", u128::from_le_bytes(bytes)));
    fs::create_dir(&root).unwrap();
    let local = root.join("fake-local");
    let roaming = root.join("fake-roaming");
    fs::create_dir(&local).unwrap();
    fs::create_dir(&roaming).unwrap();
    Fixture {
        root,
        local,
        roaming,
    }
}

#[test]
fn scheduled_background_wake_owner_exit_and_cold_recovery() {
    schedule_owner_exit(false);
}

#[test]
fn scheduled_recurring_owner_exit_waits_for_the_next_interval() {
    schedule_owner_exit(true);
}

fn schedule_owner_exit(recurring: bool) {
    use crate::ordinary_profile::{
        OrdinarySavedNavigation, OrdinarySavedSchedules, SavedScheduleChange::ReviewInterruption,
        SavedScheduleStatus,
    };
    use crate::windows_services::VerifiedMuseExecutable;
    use serde_json::{json, Value};
    use std::{
        os::windows::io::{FromRawHandle, OwnedHandle},
        process::{Child, Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    const OWNER: &str = "MUSEBENCH_SCHEDULE_TEST_OWNER";
    const NAME: &str = "disposable-profile";
    let until = || Instant::now() + Duration::from_secs(12);
    let oracle = |root: &Path, helper: &str, phase: &str, args: &[&str]| -> Value {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .env("CARGO_TARGET_DIR", schedule_target())
            .arg(format!("test/fixtures/{helper}.mjs"))
            .arg(phase)
            .arg(root.join(NAME).join("source-data"))
            .arg(root.join(NAME).join("new-projects"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{helper} {phase}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let wake =
        |root: &Path, phase: &str, args: &[&str]| oracle(root, "native-schedule-wake", phase, args);
    if std::env::var_os(OWNER).is_some() {
        let root = std::env::current_dir().unwrap();
        let base = schedule_target().join("private-window-proofs");
        let name = root.file_name().unwrap().to_str().unwrap();
        let suffix = name.strip_prefix("schedule-").unwrap();
        assert!(suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(
            root.canonicalize().unwrap(),
            base.canonicalize().unwrap().join(name)
        );
        let fixture = Fixture {
            local: root.join("fake-local"),
            roaming: root.join("fake-roaming"),
            root: root.clone(),
        };
        let profile = Arc::new(fixture.create(NAME).unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        roots.initialize_new_controller().unwrap();
        let ids = oracle(&root, "native-cold-navigation", "seed", &[]);
        let project = ids["projects"][1].as_str().unwrap();
        let selected = OrdinarySavedNavigation::create_disconnected_muse(
            profile.clone(),
            project,
            ids["chats"][3].as_str(),
            "Keep my selected chat",
            until(),
        )
        .unwrap();
        oracle(&root, "native-cold-exec-turn", "seed", &[&selected]);
        let open = || {
            Arc::new(
                OrdinarySavedSchedules::open(profile.clone(), project, Some(&selected), until())
                    .unwrap(),
            )
        };
        VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
            let marker = image
                .committed_application_path()
                .unwrap()
                .parent()
                .unwrap()
                .join("first.pid");
            let mode = if recurring { "seed-recurring" } else { "seed" };
            let seed = wake(&root, mode, &[&selected]);
            let missed = open().arm(0, image.clone(), selection, until()).unwrap();
            assert_eq!(missed.tick().unwrap(), SavedScheduleStatus::Skipped);
            assert!(missed.finished());
            assert_eq!(missed.tick().unwrap(), SavedScheduleStatus::Paused);
            let expired = wake(&root, "expired", &[&selected]);
            // The finished grant is still retained, but cannot keep the profile
            // slot or admit another occurrence while the next grant is active.
            let page = open();
            let runtime = page.arm(1, image.clone(), selection, until()).unwrap();
            assert!(page.arm(1, image, selection, until()).is_err());
            let worker = runtime.clone();
            let tick = thread::spawn(move || worker.tick());
            let limit = until();
            let pid = loop {
                if tick.is_finished() {
                    panic!(
                        "Schedule finished before interruption: {:?}",
                        tick.join().unwrap()
                    );
                }
                if let Some(pid) = fs::read_to_string(&marker)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                {
                    break pid;
                }
                assert!(Instant::now() < limit, "no live scheduled peer");
                thread::sleep(Duration::from_millis(20));
            };
            let run = runtime.current_run().unwrap();
            assert_eq!(runtime.tick().unwrap(), SavedScheduleStatus::Waiting);
            assert_eq!(missed.tick().unwrap(), SavedScheduleStatus::Paused);
            let issued = wake(&root, "issued", &[&selected, &run]);
            assert_eq!(runtime.current_run().as_deref(), Some(run.as_str()));
            let observed = json!({"seed":seed,"expired":expired,"issued":issued,"peerPid":pid});
            fs::write(root.join("live.json"), observed.to_string()).unwrap();
            fs::write(root.join("ready"), []).unwrap();
            panic!(
                "Expected owner interruption, got {:?}",
                tick.join().unwrap()
            );
        });
    }

    struct Host(Child);
    impl Drop for Host {
        fn drop(&mut self) {
            if self.0.try_wait().ok().flatten().is_none() {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }
    let f = schedule_fixture();
    eprintln!("Schedule evidence {}", f.root.display());
    let mut host = Host(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                thread::current().name().unwrap(),
                "--nocapture",
                "--test-threads=1",
            ])
            .current_dir(&f.root)
            .env(OWNER, "1")
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let limit = Instant::now() + Duration::from_secs(50);
    while !f.root.join("ready").is_file() {
        assert!(
            host.0.try_wait().unwrap().is_none(),
            "schedule host exited before dispatch"
        );
        assert!(
            Instant::now() < limit,
            "timed out waiting for live scheduled work"
        );
        thread::sleep(Duration::from_millis(25));
    }
    let live: Value = serde_json::from_slice(&fs::read(f.root.join("live.json")).unwrap()).unwrap();
    let pid = u32::try_from(live["peerPid"].as_u64().unwrap()).unwrap();
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
    }
    // Observe the pinned peer through a synchronize-only handle. Only the
    // specific test host we launched is terminated, never a process by PID.
    let handle = unsafe { OpenProcess(0x00100000, 0, pid) };
    assert!(!handle.is_null());
    let peer = unsafe { OwnedHandle::from_raw_handle(handle) };
    assert_eq!(unsafe { WaitForSingleObject(peer.as_raw_handle(), 0) }, 258);
    host.0.kill().unwrap();
    assert!(!host.0.wait().unwrap().success());
    assert_eq!(
        unsafe { WaitForSingleObject(peer.as_raw_handle(), 5000) },
        0
    );

    let project = live["seed"]["project"].as_str().unwrap();
    let selected = live["seed"]["selected"].as_str().unwrap();
    let run = live["issued"]["runId"].as_str().unwrap();
    let reopen = || {
        let profile = Arc::new(
            reopen_inner(
                &f.root.join(NAME),
                PolicySource::Test(f.local.clone(), f.roaming.clone()),
            )
            .unwrap(),
        );
        OrdinarySavedSchedules::open(profile, project, Some(selected), until()).unwrap()
    };
    let interrupted = reopen();
    assert!(interrupted.rows()[1].interrupted && !interrupted.armable(1));
    let pending = wake(&f.root, "pending-reopen", &[selected, run]);
    assert_eq!(pending, live["issued"]);
    interrupted.change(1, ReviewInterruption, until()).unwrap();
    assert!(interrupted.change(1, ReviewInterruption, until()).is_err());
    drop(interrupted);
    let recovered = wake(&f.root, "recovered", &[selected, run]);
    let after = Arc::new(reopen());
    assert!(!after.rows()[1].interrupted && !after.rows()[1].enabled);
    assert_eq!(after.armable(1), recurring);
    assert!(after.change(1, ReviewInterruption, until()).is_err());
    assert!(after.history(1, until()).unwrap().outcomes[0].has_chat);
    if recurring {
        // There is another attempt available. A fresh grant can authorize
        // only the next interval, even after several immediate timer wakes.
        assert!(after.rows()[1].attempts < u64::from(after.rows()[1].max_runs));
        VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
            let next = after.arm(1, image, selection, until()).unwrap();
            for _ in 0..3 {
                assert_eq!(next.tick().unwrap(), SavedScheduleStatus::Waiting);
                assert!(!next.running() && !next.finished());
            }
            next.stop();
            next.pause().unwrap();
            assert!(next.finished());
            assert_eq!(next.tick().unwrap(), SavedScheduleStatus::Paused);
        });
    }
    drop(after);
    let checked = wake(&f.root, "verify", &[selected, run]);
    assert_eq!(checked, recovered);
    let proof = json!({"live":live,"peerExited":true,"coldPending":pending,"recovered":recovered,
        "originalReadback":checked,"duplicateReviewRejected":true,"rearmed":recurring,
        "waitingWakesAfterFreshGrant":if recurring {3} else {0}});
    fs::write(
        f.root.join("proof.json"),
        serde_json::to_vec_pretty(&proof).unwrap(),
    )
    .unwrap();
    eprintln!("Scheduled work cold readback {proof}");
}
