//! Adapter ordering tests only. All owner/identity facts below are synthetic.
use musebench_platform::process::ProcessError;
#[path = "../src/process/measurement_bootstrap.rs"]
mod measurement_bootstrap;
#[path = "../src/process/measurement_owner_adapter.rs"]
mod measurement_owner_adapter;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use measurement_bootstrap::Ready;
use measurement_owner_adapter::RetainedMeasurementOwner;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

struct ScriptedOwner {
    read: VecDeque<Vec<u8>>,
    active: Option<Vec<u8>>,
    operations: Vec<&'static str>,
    verify_ok: bool,
    fence_ok: bool,
    quarantined: bool,
    panic_verify: bool,
    fail_commit: bool,
    inject_queued: bool,
}
impl RetainedMeasurementOwner for ScriptedOwner {
    fn write(&mut self, _: &[u8], _: Instant) -> Result<(), ProcessError> {
        self.operations.push("bootstrap");
        Ok(())
    }
    fn read(&mut self, _: Instant) -> Result<Option<Vec<u8>>, ProcessError> {
        self.operations.push("read");
        Ok(self.read.pop_front())
    }
    fn commit_if_idle(&mut self, _: &[u8], _: Instant) -> Result<(), ProcessError> {
        if !self.read.is_empty() {
            return Err(ProcessError::Rejected);
        }
        self.operations.push("commit");
        if self.fail_commit {
            Err(ProcessError::CleanupUnknown)
        } else {
            self.read
                .push_back(self.active.take().ok_or(ProcessError::Rejected)?);
            Ok(())
        }
    }
    fn verify_before_commit(&mut self, ready: &Ready, _: Instant) -> Result<(), ProcessError> {
        self.operations.push("verify");
        if self.panic_verify {
            panic!("synthetic owner verification panic");
        }
        if self.inject_queued {
            self.read.push_back(vec![b'X']);
        }
        if self.verify_ok
            && ready.child_pid == 42
            && ready.source_generation == "fixture-generation"
            && ready.source_owner_id == "source-11111111-1111-4111-8111-111111111111"
        {
            Ok(())
        } else {
            Err(ProcessError::Rejected)
        }
    }
    fn fence(&mut self, _: Instant) -> Result<(), ProcessError> {
        self.operations.push("fence");
        self.quarantined = true;
        if self.fence_ok {
            Ok(())
        } else {
            Err(ProcessError::CleanupUnknown)
        }
    }
}
fn frame(v: &Value) -> Vec<u8> {
    let b = serde_json::to_vec(v).unwrap();
    let mut out = (b.len() as u32).to_le_bytes().to_vec();
    out.extend(b);
    out
}
fn fixture(verify_ok: bool, fence_ok: bool) -> (ScriptedOwner, Vec<u8>) {
    let plan = b"{\"schemaVersion\":3}";
    let digest = format!("{:x}", Sha256::digest(plan));
    let nonce = "A".repeat(43);
    let bootstrap = json!({"kind":"measurement.bootstrap","version":1,"nonce":nonce,"planBase64":STANDARD.encode(plan),"planSha256":digest,"phaseId":"phase-test","applicationOwner":{"id":"synthetic-app","generation":"synthetic-app-generation","pid":99,"createdAt":"2026-11-09T00:00:00.000Z"}});
    let ready = json!({"kind":"measurement.ready","version":1,"nonce":"A".repeat(43),"planSha256":digest,"phaseId":"phase-test","sourceGeneration":"fixture-generation","childPid":42,"sourceOwnerId":"source-11111111-1111-4111-8111-111111111111"});
    let mut active = ready.clone();
    active["kind"] = json!("measurement.active");
    (
        ScriptedOwner {
            read: VecDeque::from([frame(&ready)]),
            active: Some(frame(&active)),
            operations: Vec::new(),
            verify_ok,
            fence_ok,
            quarantined: false,
            panic_verify: false,
            fail_commit: false,
            inject_queued: false,
        },
        serde_json::to_vec(&bootstrap).unwrap(),
    )
}
#[test]
fn one_borrowed_owner_runs_gate_between_ready_and_commit() {
    let (mut owner, mut raw) = fixture(true, true);
    let identity = std::ptr::addr_of!(owner);
    let ready = measurement_owner_adapter::exchange(
        &mut owner,
        &mut raw,
        "fixture-generation",
        42,
        Instant::now() + Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(ready.child_pid, 42);
    assert_eq!(std::ptr::addr_of!(owner), identity);
    assert_eq!(
        owner.operations,
        ["bootstrap", "read", "verify", "commit", "read"]
    );
    assert!(!owner.quarantined);
    assert!(raw.iter().all(|b| *b == 0));
}
#[test]
fn failed_gate_fences_same_owner_without_commit_or_authority() {
    let (mut owner, mut raw) = fixture(false, true);
    let identity = std::ptr::addr_of!(owner);
    assert!(measurement_owner_adapter::exchange(
        &mut owner,
        &mut raw,
        "fixture-generation",
        42,
        Instant::now() + Duration::from_secs(5)
    )
    .is_err());
    assert_eq!(std::ptr::addr_of!(owner), identity);
    assert_eq!(owner.operations, ["bootstrap", "read", "verify", "fence"]);
    assert!(owner.quarantined);
    assert!(raw.iter().all(|b| *b == 0));
}
#[test]
fn failed_fence_still_leaves_same_owner_quarantined_and_no_commit() {
    let (mut owner, mut raw) = fixture(false, false);
    let identity = std::ptr::addr_of!(owner);
    assert!(measurement_owner_adapter::exchange(
        &mut owner,
        &mut raw,
        "fixture-generation",
        42,
        Instant::now() + Duration::from_secs(5)
    )
    .is_err());
    assert_eq!(std::ptr::addr_of!(owner), identity);
    assert!(!owner.operations.contains(&"commit"));
    assert!(owner.quarantined);
}

#[test]
fn uncertain_commit_fences_same_owner_and_never_reads_active() {
    let (mut owner, mut raw) = fixture(true, true);
    owner.fail_commit = true;
    let identity = std::ptr::addr_of!(owner);
    assert!(measurement_owner_adapter::exchange(
        &mut owner,
        &mut raw,
        "fixture-generation",
        42,
        Instant::now() + Duration::from_secs(5)
    )
    .is_err());
    assert_eq!(std::ptr::addr_of!(owner), identity);
    assert_eq!(
        owner.operations,
        ["bootstrap", "read", "verify", "commit", "fence"]
    );
    assert!(owner.quarantined);
    assert!(raw.iter().all(|b| *b == 0));
}
#[test]
fn panicking_owner_gate_quarantines_same_owner_and_wipes_input() {
    let (mut owner, mut raw) = fixture(true, true);
    owner.panic_verify = true;
    let identity = std::ptr::addr_of!(owner);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        measurement_owner_adapter::exchange(
            &mut owner,
            &mut raw,
            "fixture-generation",
            42,
            Instant::now() + Duration::from_secs(5),
        )
    }));
    assert!(result.is_err());
    assert_eq!(std::ptr::addr_of!(owner), identity);
    assert!(owner.quarantined);
    assert!(!owner.operations.contains(&"commit"));
    assert!(raw.iter().all(|b| *b == 0));
}
#[test]
fn already_queued_bytes_prevent_commit_and_quarantine_same_owner() {
    let (mut owner, mut raw) = fixture(true, true);
    owner.inject_queued = true;
    let identity = std::ptr::addr_of!(owner);
    assert!(measurement_owner_adapter::exchange(
        &mut owner,
        &mut raw,
        "fixture-generation",
        42,
        Instant::now() + Duration::from_secs(5)
    )
    .is_err());
    assert_eq!(std::ptr::addr_of!(owner), identity);
    assert!(owner.operations.contains(&"verify"));
    assert!(!owner.operations.contains(&"commit"));
    assert!(owner.quarantined);
    assert!(raw.iter().all(|b| *b == 0));
}
