#![cfg(windows)]
use musebench_platform::{
    process::{HostLaunch, OwnedHost, ProcessError},
    profile::PilotProfile,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::Arc,
    time::{Duration, Instant},
};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "musebench-process-fence-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        Self(root)
    }
    fn data(&self) -> PathBuf {
        self.0.join("profiles/run")
    }
    fn profile(&self) -> Arc<PilotProfile> {
        Arc::new(PilotProfile::open(&self.0, &self.data()).unwrap())
    }
    fn launch(&self, generation: &str) -> HostLaunch {
        HostLaunch {
            node_exe: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
            helper_exe: repo().join("native/bin/MuseBenchJob.exe"),
            working_dir: repo(),
            host_script: repo().join("src/compat/rust-host.mjs"),
            generation: generation.into(),
            // The helper bounds its owned job even if this test process fails.
            timeout: Some(Duration::from_secs(30)),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // Retained leases occur only inside a dedicated child process. Its
        // parent reaches this removal after observing the child's actual exit.
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn request(host: &mut OwnedHost, method: &str) -> Value {
    let request = json!({"protocol":1,"generation":host.generation(),"kind":"request","requestId":method,"method":method,"params":{}});
    let payload = serde_json::to_vec(&request).unwrap();
    let mut frame = (payload.len() as u32).to_le_bytes().to_vec();
    frame.extend(payload);
    host.write_frame(&frame).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut bytes = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "bounded host response deadline");
        if let Some(chunk) = host.read_stdout(Duration::from_millis(100)).unwrap() {
            bytes.extend(chunk);
            if bytes.len() >= 4 {
                let len = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
                assert!(len <= 1024 * 1024);
                if bytes.len() >= len + 4 {
                    let response: Value = serde_json::from_slice(&bytes[4..4 + len]).unwrap();
                    assert!(response.get("error").is_none(), "{response}");
                    assert_eq!(response["requestId"], method);
                    return response;
                }
            }
        }
    }
}

#[test]
fn normal_close_releases_records_and_late_fence_is_rejected() {
    let f = Fixture::new();
    let profile = f.profile();
    let mut host = OwnedHost::launch(profile.clone(), f.launch("normal-a")).unwrap();
    request(&mut host, "hello");
    request(&mut host, "shutdown");
    let receipt = host.confirm_normal_exit(Duration::from_secs(8)).unwrap();
    assert_eq!(receipt.reason, "rootExit");
    assert_eq!(receipt.root_exit, Some(0));
    assert!(!host.replacement_fenced());
    assert_eq!(host.stop_fenced().unwrap_err(), ProcessError::Rejected);
    assert!(!host.replacement_fenced());
    assert!(!f.data().join(".rust-profile-owner.json").exists());
    assert!(!f.data().join(".rust-host-owner.json").exists());
    drop(host);
    let mut next = OwnedHost::launch(profile.clone(), f.launch("normal-b")).unwrap();
    request(&mut next, "hello");
    // Existing stop() still releases records on verified forced cleanup.
    assert_eq!(next.stop().unwrap().reason, "stop");
    assert!(!next.replacement_fenced());
    assert_eq!(
        next.confirm_normal_exit(Duration::ZERO).unwrap_err(),
        ProcessError::Rejected
    );
    assert!(!next.replacement_fenced());
    assert!(!f.data().join(".rust-profile-owner.json").exists());
    assert!(!f.data().join(".rust-host-owner.json").exists());
}

struct BoundedChild(Child);
impl Drop for BoundedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
fn fenced_stop_retains_records_and_os_lease_after_owner_drop() {
    run_fenced_child("stop");
}
#[test]
fn normal_exit_guard_fences_abnormal_root_exit() {
    run_fenced_child("abnormal");
}
#[test]
fn normal_exit_guard_fences_forced_timeout() {
    run_fenced_child("timeout");
}
fn run_fenced_child(mode: &str) {
    let f = Fixture::new();
    let mut child = BoundedChild(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "fenced_owner_child", "--nocapture"])
            .env("MUSEBENCH_FENCE_TEST_ROOT", &f.0)
            .env("MUSEBENCH_FENCE_TEST_MODE", mode)
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert!(status.success(), "fenced child failed: {status}");
            break;
        }
        assert!(Instant::now() < deadline, "bounded child deadline");
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(f.data().join(".rust-profile-owner.json").exists());
    assert_eq!(
        f.data().join(".rust-host-owner.json").exists(),
        mode != "abnormal"
    );
    // Actual process exit releases the retained OS lease; records remain fenced.
    let after_exit = f.profile();
    drop(after_exit);
}

#[test]
fn fenced_owner_child() {
    let Some(root) = std::env::var_os("MUSEBENCH_FENCE_TEST_ROOT") else {
        return;
    };
    let f = std::mem::ManuallyDrop::new(Fixture(PathBuf::from(root)));
    let mode = std::env::var("MUSEBENCH_FENCE_TEST_MODE").unwrap();
    let profile = f.profile();
    let mut launch = f.launch("fenced-a");
    if mode == "timeout" {
        launch.timeout = Some(Duration::from_secs(3));
    } else if mode == "abnormal" {
        // Execute the actual fixture host entry point, with its real controller
        // close and shutdown response, then simulate a nonzero root exit.
        let script = f.0.join("abnormal-exit.mjs");
        let entry = repo().join("src/compat/rust-host.mjs");
        fs::write(&script, format!(
            "import {{pathToFileURL}} from 'node:url'; process.on('beforeExit',()=>{{process.exitCode=1;}}); process.argv[1]={}; await import(pathToFileURL(process.argv[1]).href);",
            serde_json::to_string(entry.to_string_lossy().trim_start_matches(r"\\?\")).unwrap()
        )).unwrap();
        launch.host_script = script;
    }
    let mut host = OwnedHost::launch(profile.clone(), launch).unwrap();
    request(&mut host, "hello");
    let parent_before = fs::read(f.data().join(".rust-profile-owner.json")).unwrap();
    let host_before = fs::read(f.data().join(".rust-host-owner.json")).unwrap();
    let receipt = if mode == "stop" {
        host.stop_fenced().unwrap()
    } else {
        if mode == "abnormal" {
            request(&mut host, "shutdown");
        }
        assert_eq!(
            host.confirm_normal_exit(Duration::from_secs(8))
                .unwrap_err(),
            ProcessError::CleanupUnknown
        );
        host.confirm_exit(Duration::ZERO).unwrap()
    };
    assert_eq!(receipt.active_processes, 0);
    let reason = match mode.as_str() {
        "abnormal" => "rootExit",
        "timeout" => "timeout",
        _ => "stop",
    };
    assert_eq!(receipt.reason, reason);
    assert_eq!(
        receipt.helper_exit,
        if mode == "abnormal" { 1 } else { 130 }
    );
    assert!(host.cleanup_confirmed());
    assert!(host.replacement_fenced());
    assert_eq!(
        host.confirm_normal_exit(Duration::ZERO).unwrap_err(),
        ProcessError::CleanupUnknown
    );
    assert_eq!(host.confirm_exit(Duration::ZERO).unwrap().reason, reason);
    assert_eq!(host.stop().unwrap().reason, reason);
    assert_eq!(host.stop_fenced().unwrap().reason, reason);
    assert!(host.replacement_fenced());
    assert!(OwnedHost::launch(profile.clone(), f.launch("fenced-b")).is_err());
    drop(host);
    assert!(
        fs::read(f.data().join(".rust-profile-owner.json")).unwrap() == parent_before,
        "profile owner record must remain unchanged"
    );
    if mode != "abnormal" {
        assert!(
            fs::read(f.data().join(".rust-host-owner.json")).unwrap() == host_before,
            "host owner record must remain unchanged"
        );
    }
    assert!(OwnedHost::launch(profile.clone(), f.launch("fenced-c")).is_err());
    drop(profile);
    assert!(PilotProfile::open(&f.0, &f.data()).is_err());
}

#[test]
fn oversized_frame_is_rejected_without_poisoning_normal_shutdown() {
    let f = Fixture::new();
    let profile = f.profile();
    let mut host = OwnedHost::launch(profile, f.launch("oversized-frame")).unwrap();
    request(&mut host, "hello");
    assert_eq!(
        host.write_frame(&vec![0; 1024 * 1024 + 5]),
        Err(ProcessError::Disconnected)
    );
    request(&mut host, "shutdown");
    let receipt = host.confirm_normal_exit(Duration::from_secs(8)).unwrap();
    assert_eq!(receipt.reason, "rootExit");
    assert_eq!(receipt.root_exit, Some(0));
    assert_eq!(receipt.helper_exit, 0);
    assert!(!f.data().join(".rust-profile-owner.json").exists());
    assert!(!f.data().join(".rust-host-owner.json").exists());
}
