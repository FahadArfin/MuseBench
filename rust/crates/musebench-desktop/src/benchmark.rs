//! Portable validation of the one finite synthetic benchmark. No GUI or actions.
use musebench_platform::profile::PilotProfile;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const STARTUP_TEXT: &str = "Synthetic startup 🧭";
const WORKLOADS: [&str; 3] = ["idle-code", "loaded-history", "streaming"];
const HISTORY_TASK: &str = "fixture-history";
const STREAM_TASKS: [&str; 4] = [
    "fixture-stream-0",
    "fixture-stream-1",
    "fixture-stream-2",
    "fixture-stream-3",
];
const MESSAGES_HASH: &str = "29cd0b7a10338b3fc636540b9eebc39bcfa015c2dd25bb1ffa6789ed97a64bd6";
const STREAMS_HASH: &str = "77689f04f929c002d889638fe190334ddf91a5681066e10c1355505021a76c6b";

/// Finalize only after the owning service has drained and checked its host.
pub fn finish_native_receipt(observation: &mut Value, receipt: &crate::chat_service::Cleanup) {
    let clean = receipt.fully_confirmed() && receipt.error.is_none();
    observation["cleanup"] = serde_json::json!(if clean { "confirmed" } else { "unknown" });
    observation["controllerCleanup"] = serde_json::json!(&receipt);
    if clean
        && observation["status"] != "failed"
        && observation["controller"]["status"] == "complete"
    {
        observation["status"] = json!("complete");
    }
    if !clean {
        observation["status"] = serde_json::json!("failed");
        observation["error"] = serde_json::json!(receipt
            .error
            .as_deref()
            .unwrap_or("Controller persistence or owned termination was not confirmed."));
    } else if observation["status"] != "failed" && observation["controller"]["status"] != "complete"
    {
        observation["status"] = json!("failed");
        observation["error"] = json!("Fixed benchmark workload did not complete before shutdown.");
    }
}

pub fn native_receipt_status(
    kind: &str,
    controller_status: Option<&str>,
    close_requested: bool,
) -> &'static str {
    if !close_requested && (kind == "startup" || controller_status.is_none_or(|s| s == "waiting")) {
        "startup-ready"
    } else {
        "running"
    }
}

pub fn native_observation_due(ready: bool, _close_requested: bool, closing: bool) -> bool {
    ready && !closing
}

#[derive(Debug, Clone)]
pub struct BenchmarkPlan {
    pub generation: String,
    pub sha256: String,
    pub mode: String,
    pub kind: String,
    pub path: PathBuf,
}
impl BenchmarkPlan {
    pub fn read(profile: &PilotProfile, path: &Path) -> Result<Self, String> {
        let bytes = profile
            .read_benchmark_plan(path)
            .map_err(|_| "Fixed benchmark plan path or file refused.".to_string())?;
        // The profile safely bounds reads at64KiB; the approved JS host accepts16KiB.
        if bytes.is_empty() || bytes.len() > 16384 {
            return Err("Fixed benchmark plan exceeds host byte bound.".into());
        }
        let value: Value =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid benchmark plan JSON or UTF-8.")?;
        let generation = value["generation"]
            .as_str()
            .filter(|s| uuid(s))
            .ok_or("Invalid lower-case benchmark UUID.")?;
        let mode = value["mode"]
            .as_str()
            .filter(|s| ["native-code", "mixed-webview"].contains(s))
            .ok_or("Unsupported fixed benchmark mode.")?;
        let kind = value["kind"]
            .as_str()
            .filter(|s| ["startup", "interactive"].contains(s))
            .ok_or("Unsupported fixed benchmark kind.")?;
        let expected = json!({"schemaVersion":2,"id":"code-history-streams-benchmark-v2","generation":generation,"mode":mode,"kind":kind,"fixturePlan":"code-history-streams-v1","viewport":{"width":1280,"height":900},"fonts":{"uiFamily":"Segoe UI","uiSizePx":13,"transcriptSizePx":14,"monoFamily":"Consolas"},"startupText":STARTUP_TEXT,"phases":[{"workload":"idle-code","durationMs":30000},{"workload":"loaded-history","durationMs":30000},{"workload":"streaming","durationMs":60000}],"inputEveryMs":2000,"streamSwitchEveryMs":10000,"autoCloseDelayMs":4000,"historyInitialMessages":500,"historyPrependAtMs":5000,"historyPrependPageSize":100});
        if value != expected {
            return Err("Benchmark plan must match the fixed schema and constants.".into());
        }
        Ok(Self {
            generation: generation.into(),
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            mode: mode.into(),
            kind: kind.into(),
            path: path.to_path_buf(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct ControllerObservation {
    pub raw: Value,
    pub status: String,
    pub phase: Option<String>,
    pub phase_index: i32,
    pub selected_task_id: String,
    pub sequence: u64,
    pub elapsed_ms: f64,
}
impl ControllerObservation {
    pub fn parse(bytes: &[u8], plan: &BenchmarkPlan, app_pid: u32) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > 65536 {
            return Err("Controller observation exceeds fixed byte bound.".into());
        }
        let raw: Value = serde_json::from_slice(bytes)
            .map_err(|_| "Invalid controller observation JSON or UTF-8.")?;
        keys(
            &raw,
            &[
                "schemaVersion",
                "generation",
                "planSha256",
                "appPid",
                "pid",
                "sequence",
                "status",
                "cleanup",
                "kind",
                "phase",
                "phaseIndex",
                "phaseStartedAtMs",
                "elapsedMs",
                "readinessObservedAtMs",
                "readinessSequence",
                "selectedTaskId",
                "taskIds",
                "phases",
                "controller",
                "observation",
                "historyReadReceipt",
                "missingCapabilities",
            ],
            &["error"],
        )?;
        if app_pid == 0
            || raw["schemaVersion"] != 1
            || raw["generation"] != plan.generation
            || raw["planSha256"] != plan.sha256
            || raw["appPid"] != app_pid
            || raw["kind"] != plan.kind
            || !pid(&raw["pid"])
        {
            return Err("Controller observation owner, plan or generation mismatch.".into());
        }
        let sequence = decimal_u64(&raw["sequence"])?;
        if sequence == 0 {
            return Err("Controller sequence must be positive.".into());
        }
        let status = raw["status"]
            .as_str()
            .filter(|s| ["waiting", "running", "complete", "failed", "closed"].contains(s))
            .ok_or("Invalid controller status.")?
            .to_owned();
        let cleanup = raw["cleanup"]
            .as_str()
            .filter(|s| ["pending", "confirmed", "unknown"].contains(s))
            .ok_or("Invalid controller cleanup.")?;
        if status == "closed" && cleanup == "pending"
            || ["waiting", "running", "complete"].contains(&status.as_str()) && cleanup != "pending"
        {
            return Err("Controller status and cleanup disagree.".into());
        }
        let phase = if raw["phase"].is_null() {
            None
        } else {
            Some(
                raw["phase"]
                    .as_str()
                    .filter(|s| WORKLOADS.contains(s))
                    .ok_or("Unknown controller phase.")?
                    .to_owned(),
            )
        };
        let index = raw["phaseIndex"]
            .as_i64()
            .filter(|n| (-1..=2).contains(n))
            .ok_or("Invalid controller phase index.")? as i32;
        if phase
            .as_ref()
            .map_or(index != -1, |s| index < 0 || WORKLOADS[index as usize] != s)
        {
            return Err("Controller phase/index mismatch.".into());
        }
        if plan.kind == "startup" && phase.is_some()
            || status == "waiting" && phase.is_some()
            || plan.kind == "interactive"
                && ["running", "complete"].contains(&status.as_str())
                && phase.is_none()
        {
            return Err("Controller phase is inconsistent with its scenario.".into());
        }
        let elapsed = finite(&raw["elapsedMs"])?;
        if elapsed > 3_600_000.0 {
            return Err("Controller scenario exceeded bounded clock range.".into());
        }
        if let Some(start) = optional_finite(&raw["phaseStartedAtMs"])? {
            if phase.is_none() || start > elapsed {
                return Err("Invalid controller phase start.".into());
            }
        } else if phase.is_some() {
            return Err("Controller phase start missing.".into());
        }
        let ready = optional_finite(&raw["readinessObservedAtMs"])?;
        let ready_sequence = if raw["readinessSequence"].is_null() {
            None
        } else {
            let value = decimal_u64(&raw["readinessSequence"])?;
            if value == 0 {
                return Err("Readiness sequence must be positive.".into());
            }
            Some(value)
        };
        if ready.is_some() != ready_sequence.is_some()
            || ["running", "complete"].contains(&status.as_str()) && ready.is_none()
        {
            return Err("Controller readiness identity missing.".into());
        }
        let selected = raw["selectedTaskId"]
            .as_str()
            .filter(|s| *s == HISTORY_TASK || STREAM_TASKS.contains(s))
            .ok_or("Unknown fixed selected task.")?
            .to_owned();
        if phase.as_deref() == Some("streaming") {
            if !STREAM_TASKS.contains(&selected.as_str()) {
                return Err("Streaming controller selected a non-stream task.".into());
            }
        } else if selected != HISTORY_TASK {
            return Err("Non-stream phase selected a stream task.".into());
        }
        keys(&raw["taskIds"], &["history", "streams"], &[])?;
        if raw["taskIds"]["history"] != HISTORY_TASK
            || raw["taskIds"]["streams"] != json!(STREAM_TASKS)
        {
            return Err("Fixed controller task identities changed.".into());
        }
        let phases = raw["phases"]
            .as_array()
            .filter(|v| v.len() <= 3)
            .ok_or("Invalid controller phase receipts.")?;
        let mut previous_end = 0.0;
        for (i, p) in phases.iter().enumerate() {
            keys(
                p,
                &["workload", "startedAtMs", "endedAtMs", "actualDurationMs"],
                &[],
            )?;
            let start = finite(&p["startedAtMs"])?;
            let end = finite(&p["endedAtMs"])?;
            let duration = finite(&p["actualDurationMs"])?;
            if p["workload"] != WORKLOADS[i]
                || end < start
                || start < previous_end
                || end > elapsed
                || duration < [30000.0, 30000.0, 60000.0][i]
                || (end - start - duration).abs() > 0.01
            {
                return Err("Controller phase timing/order mismatch.".into());
            }
            previous_end = end;
        }
        if plan.kind == "startup" && !phases.is_empty()
            || status == "complete" && plan.kind == "interactive" && phases.len() != 3
        {
            return Err("Incomplete or unexpected controller phases.".into());
        }
        if status == "complete"
            && plan.kind == "interactive"
            && (index != 2
                || phase.as_deref() != Some("streaming")
                || (finite(&raw["phaseStartedAtMs"])? - finite(&phases[2]["startedAtMs"])?).abs()
                    > 0.01)
        {
            return Err("Complete controller status must bind the final streaming phase.".into());
        }
        if status == "running" && plan.kind == "interactive" && phases.len() != index as usize {
            return Err("Running controller phase cannot already be completed.".into());
        }
        validate_diagnostics(&raw["controller"])?;
        if phase
            .as_ref()
            .is_some_and(|p| raw["controller"]["workload"] != *p)
            || phase.as_deref() == Some("streaming")
                && raw["controller"]["controllerStreamTasks"] != 4
        {
            return Err("Controller phase/workload diagnostics disagree.".into());
        }
        keys(&raw["observation"], &["selectedTaskId", "streams"], &[])?;
        if raw["observation"]["selectedTaskId"] != selected {
            return Err("Controller observation selected-task mismatch.".into());
        }
        let streams = raw["observation"]["streams"]
            .as_array()
            .filter(|s| s.len() <= 4)
            .ok_or("Invalid controller stream observations.")?;
        let mut seen = std::collections::BTreeSet::new();
        for stream in streams {
            keys(
                stream,
                &[
                    "taskId",
                    "bodyId",
                    "recordRevision",
                    "textSha256",
                    "utf8Bytes",
                ],
                &[],
            )?;
            let task = stream["taskId"].as_str().ok_or("Missing stream task.")?;
            let i = STREAM_TASKS
                .iter()
                .position(|s| *s == task)
                .ok_or("Unknown stream task.")?;
            if !seen.insert(task)
                || stream["bodyId"] != format!("runtime:stream-chat-{i}")
                || !hash(&stream["recordRevision"])
                || !hash(&stream["textSha256"])
                || stream["utf8Bytes"]
                    .as_u64()
                    .is_none_or(|n| n > 4 * 1024 * 1024)
            {
                return Err("Invalid fixed stream body identity or bound.".into());
            }
        }
        if phase.as_deref() == Some("streaming")
            && ["running", "complete"].contains(&status.as_str())
            && streams.len() != 4
        {
            return Err("All four controller streams must be observed.".into());
        }
        if !raw["historyReadReceipt"].is_null() {
            validate_history_receipt(&raw["historyReadReceipt"])?;
        }
        let missing = raw["missingCapabilities"]
            .as_array()
            .filter(|v| v.len() <= 100)
            .ok_or("Invalid missing-capability observations.")?;
        if missing
            .iter()
            .any(|v| v.as_str().is_none_or(|s| s.len() > 500))
            || raw
                .get("error")
                .is_some_and(|v| v.as_str().is_none_or(|s| s.len() > 200))
        {
            return Err("Controller diagnostics exceed bounds.".into());
        }
        Ok(Self {
            raw,
            status,
            phase,
            phase_index: index,
            selected_task_id: selected,
            sequence,
            elapsed_ms: elapsed,
        })
    }
}
fn keys(value: &Value, required: &[&str], optional: &[&str]) -> Result<(), String> {
    let object = value
        .as_object()
        .ok_or("Expected bounded observation object.")?;
    if required.iter().any(|key| !object.contains_key(*key))
        || object
            .keys()
            .any(|k| !required.contains(&k.as_str()) && !optional.contains(&k.as_str()))
    {
        return Err("Unknown or missing controller observation field.".into());
    }
    Ok(())
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}
fn hash(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
fn pid(v: &Value) -> bool {
    v.as_u64().is_some_and(|n| n > 0 && n <= u32::MAX as u64)
}
fn decimal_u64(v: &Value) -> Result<u64, String> {
    let s = v.as_str().ok_or("Expected decimal u64 string.")?;
    if s.is_empty()
        || s.len() > 20
        || s.len() > 1 && s.starts_with('0')
        || !s.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("Invalid decimal u64 string.".into());
    }
    s.parse().map_err(|_| "Decimal u64 overflow.".into())
}
fn finite(v: &Value) -> Result<f64, String> {
    v.as_f64()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or_else(|| "Invalid nonnegative finite observation clock.".into())
}
fn optional_finite(v: &Value) -> Result<Option<f64>, String> {
    if v.is_null() {
        Ok(None)
    } else {
        finite(v).map(Some)
    }
}
fn validate_diagnostics(v: &Value) -> Result<(), String> {
    keys(
        v,
        &[
            "fixturePlan",
            "workload",
            "elapsedMs",
            "providerRequests",
            "controllerStreamTasks",
            "runtimeCallbacks",
            "corpusHashes",
        ],
        &[],
    )?;
    if v["fixturePlan"] != "code-history-streams-v1"
        || v["workload"]
            .as_str()
            .is_none_or(|w| !WORKLOADS.contains(&w))
        || v["providerRequests"] != 0
        || v["controllerStreamTasks"].as_u64().is_none_or(|n| n > 4)
        || v["runtimeCallbacks"].as_u64().is_none()
        || finite(&v["elapsedMs"])? > 120000.0
    {
        return Err("Invalid fixed controller diagnostics.".into());
    }
    keys(&v["corpusHashes"], &["messages", "streams"], &[])?;
    if v["corpusHashes"]["messages"] != MESSAGES_HASH
        || v["corpusHashes"]["streams"] != STREAMS_HASH
    {
        return Err("Frozen controller corpus hash mismatch.".into());
    }
    Ok(())
}
fn validate_history_receipt(v: &Value) -> Result<(), String> {
    keys(
        v,
        &[
            "source",
            "historyPageReads",
            "historyBodyReads",
            "bodySha256",
            "loadedIds",
            "loadedIdsSha256",
            "loadedContentSha256",
        ],
        &[],
    )?;
    let ids = v["loadedIds"]
        .as_array()
        .filter(|ids| ids.len() == 600)
        .ok_or("Controller loaded history must include600 identities.")?;
    if v["source"] != "actual-controller-history"
        || v["historyPageReads"]
            .as_u64()
            .is_none_or(|n| n == 0 || n > 1000)
        || v["historyBodyReads"]
            .as_u64()
            .is_none_or(|n| !(600..=100000).contains(&n))
        || !["bodySha256", "loadedIdsSha256", "loadedContentSha256"]
            .iter()
            .all(|k| hash(&v[*k]))
        || ids
            .iter()
            .enumerate()
            .any(|(i, v)| *v != format!("message-{:05}", 9400 + i))
    {
        return Err("Controller canonical history receipt mismatch.".into());
    }
    let encoded = serde_json::to_vec(ids).map_err(|_| "Invalid loaded identities.")?;
    if v["loadedIdsSha256"] != format!("{:x}", Sha256::digest(encoded)) {
        return Err("Controller loaded-identity digest mismatch.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, path::PathBuf};
    const GENERATION: &str = "01234567-89ab-4cde-8fab-0123456789ab";
    // Literal raw bytes: independent of serde_json's unified preserve_order feature.
    const RAW_PLAN: &str = concat!(
        r#"{"autoCloseDelayMs":4000,"fixturePlan":"code-history-streams-v1","fonts":{"monoFamily":"Consolas","transcriptSizePx":14,"uiFamily":"Segoe UI","uiSizePx":13},"generation":"01234567-89ab-4cde-8fab-0123456789ab","historyInitialMessages":500,"historyPrependAtMs":5000,"historyPrependPageSize":100,"id":"code-history-streams-benchmark-v2","inputEveryMs":2000,"kind":"interactive","mode":"native-code","phases":[{"durationMs":30000,"workload":"idle-code"},{"durationMs":30000,"workload":"loaded-history"},{"durationMs":60000,"workload":"streaming"}],"schemaVersion":2,"startupText":"Synthetic startup 🧭","streamSwitchEveryMs":10000,"viewport":{"height":900,"width":1280}}"#,
        "\n"
    );
    #[test]
    fn blocked_close_keeps_reporting_current_state_without_terminal_completion() {
        assert!(native_observation_due(true, true, false));
        assert!(!native_observation_due(true, true, true));
        assert!(!native_observation_due(false, true, false));
        assert_eq!(
            native_receipt_status("interactive", Some("complete"), true),
            "running"
        );
        assert_eq!(
            native_receipt_status("startup", Some("complete"), true),
            "running"
        );
        assert_eq!(
            native_receipt_status("startup", Some("complete"), false),
            "startup-ready"
        );
        assert_eq!(
            native_receipt_status("interactive", Some("complete"), false),
            "running"
        );
    }
    #[test]
    fn terminal_receipt_requires_workload_completion_and_successful_cleanup() {
        let clean = crate::chat_service::Cleanup {
            persistence_drained: true,
            confirmed: true,
            normal_exit: true,
            error: None,
        };
        for initial in ["startup-ready", "running"] {
            let mut value = json!({"status":initial,"cleanup":"pending","controller":{"status":"complete"},"view":{"closeBlockers":[]}});
            finish_native_receipt(&mut value, &clean);
            assert_eq!(value["status"], "complete");
            assert_eq!(value["cleanup"], "confirmed");
        }
        for value in [
            json!({"status":"startup-ready","controller":{"status":"running"}}),
            json!({"status":"complete","controller":{"status":"running"}}),
            json!({"status":"failed","controller":{"status":"complete"}}),
        ] {
            let mut value = value;
            finish_native_receipt(&mut value, &clean);
            assert_ne!(value["status"], "complete");
        }
        let mut value = json!({"status":"startup-ready","controller":{"status":"complete"}});
        finish_native_receipt(
            &mut value,
            &crate::chat_service::Cleanup {
                persistence_drained: false,
                confirmed: true,
                normal_exit: false,
                error: None,
            },
        );
        assert_eq!(value["status"], "failed");
        assert_eq!(value["cleanup"], "unknown");
        let mut value = json!({"status":"running","controller":{"status":"complete"}});
        finish_native_receipt(
            &mut value,
            &crate::chat_service::Cleanup {
                normal_exit: false,
                ..clean
            },
        );
        assert_eq!(value["status"], "failed");
        assert_eq!(value["cleanup"], "unknown");
        assert_eq!(value["controllerCleanup"]["normalExit"], false);
    }
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "musebench-benchmark-types-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(path.join("profiles/run")).unwrap();
            fs::write(path.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
            Self(path)
        }
        fn profile(&self) -> PilotProfile {
            PilotProfile::open(&self.0, &self.0.join("profiles/run")).unwrap()
        }
        fn plan(&self, value: &Value) -> PathBuf {
            let path = self.0.join("benchmark-plan.json");
            fs::write(&path, format!("{value}\n")).unwrap();
            path
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn plan() -> Value {
        json!({"schemaVersion":2,"id":"code-history-streams-benchmark-v2","generation":GENERATION,"mode":"native-code","kind":"interactive","fixturePlan":"code-history-streams-v1","viewport":{"width":1280,"height":900},"fonts":{"uiFamily":"Segoe UI","uiSizePx":13,"transcriptSizePx":14,"monoFamily":"Consolas"},"startupText":"Synthetic startup 🧭","phases":[{"workload":"idle-code","durationMs":30000},{"workload":"loaded-history","durationMs":30000},{"workload":"streaming","durationMs":60000}],"inputEveryMs":2000,"streamSwitchEveryMs":10000,"autoCloseDelayMs":4000,"historyInitialMessages":500,"historyPrependAtMs":5000,"historyPrependPageSize":100})
    }
    fn observation(plan: &BenchmarkPlan) -> Value {
        json!({"schemaVersion":1,"generation":GENERATION,"planSha256":plan.sha256,"appPid":1234,"pid":5678,"sequence":"1","status":"waiting","cleanup":"pending","kind":"interactive","phase":null,"phaseIndex":-1,"phaseStartedAtMs":null,"elapsedMs":0,"readinessObservedAtMs":null,"readinessSequence":null,"selectedTaskId":"fixture-history","taskIds":{"history":"fixture-history","streams":["fixture-stream-0","fixture-stream-1","fixture-stream-2","fixture-stream-3"]},"phases":[],"controller":{"fixturePlan":"code-history-streams-v1","workload":"loaded-history","elapsedMs":0,"providerRequests":0,"controllerStreamTasks":0,"runtimeCallbacks":0,"corpusHashes":{"messages":"29cd0b7a10338b3fc636540b9eebc39bcfa015c2dd25bb1ffa6789ed97a64bd6","streams":"77689f04f929c002d889638fe190334ddf91a5681066e10c1355505021a76c6b"}},"observation":{"selectedTaskId":"fixture-history","streams":[]},"historyReadReceipt":null,"missingCapabilities":[]})
    }

    #[test]
    fn plan_reads_exact_fixed_constants_and_hashes_raw_bytes() {
        let f = Fixture::new();
        let path = f.0.join("benchmark-plan.json");
        fs::write(&path, RAW_PLAN).unwrap();
        let owner = f.profile();
        let first = BenchmarkPlan::read(&owner, &path).unwrap();
        assert_eq!(first.generation, GENERATION);
        assert_eq!(first.mode, "native-code");
        assert_eq!(first.kind, "interactive");
        // Independent .NET SHA256 of the literal v2 UTF-8 bytes including its LF.
        assert_eq!(
            first.sha256,
            "2d4245661c1728a982ec3cc31c9686181384dd1ad4cac9ddfc1c6b15529aab2e"
        );
        assert!(first.path.is_absolute());
        // Same JSON value with different whitespace must retain a different raw-byte digest.
        fs::write(&path, serde_json::to_vec_pretty(&plan()).unwrap()).unwrap();
        let second = BenchmarkPlan::read(&owner, &path).unwrap();
        assert_ne!(first.sha256, second.sha256);
        for (pointer, value) in [
            ("/fonts/uiSizePx", json!(14)),
            ("/fonts/monoFamily", json!("Other")),
            ("/viewport/width", json!(1279)),
            ("/inputEveryMs", json!(1)),
            ("/generation", json!(GENERATION.to_uppercase())),
            ("/mode", json!("remote")),
            ("/kind", json!("infinite")),
            ("/phases/0/durationMs", json!(1)),
            ("/historyInitialMessages", json!(499)),
            ("/historyPrependAtMs", json!(4999)),
            ("/historyPrependPageSize", json!(99)),
        ] {
            let mut changed = plan();
            *changed.pointer_mut(pointer).unwrap() = value;
            let path = f.plan(&changed);
            assert!(BenchmarkPlan::read(&owner, &path).is_err(), "{pointer}");
        }
        let mut changed = plan();
        changed["command"] = json!("forbidden");
        assert!(BenchmarkPlan::read(&owner, &f.plan(&changed)).is_err());
    }
    #[test]
    fn prepend_plan_v2_is_exact_and_legacy_or_partial_plans_are_rejected() {
        let f = Fixture::new();
        let owner = f.profile();
        assert!(
            BenchmarkPlan::read(&owner, &f.plan(&plan())).is_ok(),
            "approved fixed prepend plan v2 must be accepted"
        );
        let mut legacy = plan();
        legacy["schemaVersion"] = json!(1);
        legacy["id"] = json!("code-history-streams-benchmark-v1");
        for key in [
            "historyInitialMessages",
            "historyPrependAtMs",
            "historyPrependPageSize",
        ] {
            legacy.as_object_mut().unwrap().remove(key);
        }
        assert!(
            BenchmarkPlan::read(&owner, &f.plan(&legacy)).is_err(),
            "v1 cannot claim the new common prepend workload"
        );
        for key in [
            "historyInitialMessages",
            "historyPrependAtMs",
            "historyPrependPageSize",
        ] {
            let mut partial = plan();
            partial.as_object_mut().unwrap().remove(key);
            assert!(
                BenchmarkPlan::read(&owner, &f.plan(&partial)).is_err(),
                "{key} is required"
            );
        }
    }
    #[test]
    fn plan_refuses_links_escapes_invalid_utf8_and_host_oversize() {
        let f = Fixture::new();
        let outside = Fixture::new();
        let owner = f.profile();
        let outside_path = outside.plan(&plan());
        assert!(BenchmarkPlan::read(&owner, &outside_path).is_err());
        let path = f.plan(&plan());
        fs::write(&path, b"\xff").unwrap();
        assert!(BenchmarkPlan::read(&owner, &path).is_err());
        fs::write(&path, format!("{}{}", plan(), " ".repeat(16385))).unwrap();
        assert!(BenchmarkPlan::read(&owner, &path).is_err());
        fs::remove_file(&path).unwrap();
        fs::hard_link(&outside_path, &path).unwrap();
        assert!(BenchmarkPlan::read(&owner, &path).is_err());
        fs::remove_file(&path).unwrap();
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(&outside_path, &path).unwrap();
            assert!(BenchmarkPlan::read(&owner, &path).is_err());
            fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn controller_observation_binds_plan_owned_app_and_fixed_scenario() {
        let f = Fixture::new();
        let p = BenchmarkPlan::read(&f.profile(), &f.plan(&plan())).unwrap();
        let value = observation(&p);
        let result =
            ControllerObservation::parse(&serde_json::to_vec(&value).unwrap(), &p, 1234).unwrap();
        assert_eq!(result.status, "waiting");
        assert_eq!(result.phase, None);
        assert_eq!(result.phase_index, -1);
        assert_eq!(result.sequence, 1);
        assert_eq!(result.raw, value);
        for (pointer, patch) in [
            ("/generation", json!("wrong")),
            ("/planSha256", json!("f".repeat(64))),
            ("/appPid", json!(4321)),
            ("/pid", json!(0)),
            ("/sequence", json!("01")),
            ("/sequence", json!("18446744073709551616")),
            ("/status", json!("unknown")),
            ("/selectedTaskId", json!("other")),
            ("/phase", json!("arbitrary")),
            ("/controller/providerRequests", json!(1)),
            ("/taskIds/streams/0", json!("arbitrary")),
        ] {
            let mut changed = value.clone();
            *changed.pointer_mut(pointer).unwrap() = patch;
            assert!(
                ControllerObservation::parse(&serde_json::to_vec(&changed).unwrap(), &p, 1234)
                    .is_err(),
                "{pointer}"
            );
        }
        assert!(ControllerObservation::parse(&vec![b' '; 65537], &p, 1234).is_err());
    }
    fn running_observation(p: &BenchmarkPlan, index: usize) -> Value {
        let mut value = observation(p);
        value["status"] = json!("running");
        value["phase"] = json!(WORKLOADS[index]);
        value["phaseIndex"] = json!(index);
        value["phaseStartedAtMs"] = json!([0, 30000, 60000][index]);
        value["elapsedMs"] = json!([1000, 31000, 61000][index]);
        value["readinessObservedAtMs"] = json!(9000);
        value["readinessSequence"] = json!("1");
        value["controller"]["workload"] = json!(WORKLOADS[index]);
        value["phases"]=json!((0..index).map(|i|json!({"workload":WORKLOADS[i],"startedAtMs":([0,30000,60000][i]),"endedAtMs":([30000,60000,120000][i]),"actualDurationMs":([30000,30000,60000][i])})).collect::<Vec<_>>());
        if index >= 1 {
            value["historyReadReceipt"] = json!({"source":"actual-controller-history","historyPageReads":12,"historyBodyReads":600,"bodySha256":"a".repeat(64),"loadedIds":(9400..10000).map(|i|format!("message-{i:05}")).collect::<Vec<_>>(),"loadedIdsSha256":"c1c4cec812dd3881c626ce53b594b8185b0a4439ab27e99a7e921f2edce6bc84","loadedContentSha256":"b".repeat(64)});
        }
        if index == 2 {
            value["selectedTaskId"] = json!("fixture-stream-2");
            value["observation"]["selectedTaskId"] = json!("fixture-stream-2");
            value["controller"]["controllerStreamTasks"] = json!(4);
            value["controller"]["runtimeCallbacks"] = json!(40);
            value["observation"]["streams"]=json!((0..4).map(|i|json!({"taskId":STREAM_TASKS[i],"bodyId":format!("runtime:stream-chat-{i}"),"recordRevision":"c".repeat(64),"textSha256":"d".repeat(64),"utf8Bytes":100})).collect::<Vec<_>>());
        }
        value
    }
    #[test]
    fn observed_phase_clock_and_four_stream_identities_are_consistent() {
        let f = Fixture::new();
        let p = BenchmarkPlan::read(&f.profile(), &f.plan(&plan())).unwrap();
        for index in 0..3 {
            let value = running_observation(&p, index);
            let parsed =
                ControllerObservation::parse(&serde_json::to_vec(&value).unwrap(), &p, 1234)
                    .unwrap();
            assert_eq!(parsed.phase_index, index as i32);
            assert_eq!(parsed.elapsed_ms, [1000.0, 31000.0, 61000.0][index]);
        }
        let value = running_observation(&p, 2);
        for (pointer, patch) in [
            ("/phaseIndex", json!(1)),
            ("/phaseStartedAtMs", json!(62000)),
            ("/elapsedMs", json!(-1)),
            ("/readinessSequence", json!("0")),
            ("/controller/workload", json!("idle-code")),
            ("/selectedTaskId", json!("fixture-history")),
            ("/observation/streams/0/bodyId", json!("other")),
            ("/observation/streams/0/recordRevision", json!("wrong")),
            ("/historyReadReceipt/loadedIdsSha256", json!("f".repeat(64))),
        ] {
            let mut changed = value.clone();
            *changed.pointer_mut(pointer).unwrap() = patch;
            assert!(
                ControllerObservation::parse(&serde_json::to_vec(&changed).unwrap(), &p, 1234)
                    .is_err(),
                "{pointer}"
            );
        }
        let mut changed = running_observation(&p, 0);
        changed["phases"] = json!([{"workload":"idle-code","startedAtMs":0,"endedAtMs":1000,"actualDurationMs":1000}]);
        assert!(
            ControllerObservation::parse(&serde_json::to_vec(&changed).unwrap(), &p, 1234).is_err(),
            "running phase must not already be completed"
        );
    }

    #[test]
    fn startup_observations_remain_phase_free_and_all_fixed_plan_modes_are_allowed() {
        let f = Fixture::new();
        let owner = f.profile();
        for mode in ["native-code", "mixed-webview"] {
            for kind in ["startup", "interactive"] {
                let mut value = plan();
                value["mode"] = json!(mode);
                value["kind"] = json!(kind);
                assert!(BenchmarkPlan::read(&owner, &f.plan(&value)).is_ok());
            }
        }
        let mut definition = plan();
        definition["kind"] = json!("startup");
        let p = BenchmarkPlan::read(&owner, &f.plan(&definition)).unwrap();
        let mut value = observation(&p);
        value["kind"] = json!("startup");
        value["sequence"] = json!("18446744073709551615");
        for status in ["waiting", "running", "complete", "closed"] {
            value["status"] = json!(status);
            if status != "waiting" {
                value["readinessObservedAtMs"] = json!(9000);
                value["readinessSequence"] = json!("1");
                value["elapsedMs"] = json!(4000);
            }
            if status == "closed" {
                value["cleanup"] = json!("confirmed");
            }
            let result =
                ControllerObservation::parse(&serde_json::to_vec(&value).unwrap(), &p, 1234)
                    .unwrap();
            assert_eq!(result.sequence, u64::MAX);
            assert!(result.phase.is_none());
        }
        value["phase"] = json!("idle-code");
        value["phaseIndex"] = json!(0);
        value["phaseStartedAtMs"] = json!(0);
        assert!(
            ControllerObservation::parse(&serde_json::to_vec(&value).unwrap(), &p, 1234).is_err()
        );
    }

    #[test]
    fn completed_phase_receipts_require_fixed_durations_nonoverlap_and_final_coverage() {
        let f = Fixture::new();
        let p = BenchmarkPlan::read(&f.profile(), &f.plan(&plan())).unwrap();
        for status in ["failed", "closed"] {
            let mut partial = running_observation(&p, 0);
            partial["status"] = json!(status);
            partial["cleanup"] = json!("unknown");
            assert!(
                ControllerObservation::parse(&serde_json::to_vec(&partial).unwrap(), &p, 1234)
                    .is_ok(),
                "an unfinished active phase remains valid failure/cancellation diagnostics"
            );
        }
        let mut complete = running_observation(&p, 2);
        complete["status"] = json!("complete");
        complete["elapsedMs"] = json!(120012);
        complete["phaseStartedAtMs"] = json!(60012);
        // Actual controller setup work may introduce positive gaps, including before phase0.
        complete["phases"] = json!([
            {"workload":"idle-code","startedAtMs":4,"endedAtMs":30004,"actualDurationMs":30000},
            {"workload":"loaded-history","startedAtMs":30008,"endedAtMs":60008,"actualDurationMs":30000},
            {"workload":"streaming","startedAtMs":60012,"endedAtMs":120012,"actualDurationMs":60000}
        ]);
        assert!(
            ControllerObservation::parse(&serde_json::to_vec(&complete).unwrap(), &p, 1234).is_ok()
        );
        let mut short = complete.clone();
        short["phases"][0]["endedAtMs"] = json!(1004);
        short["phases"][0]["actualDurationMs"] = json!(1000);
        assert!(
            ControllerObservation::parse(&serde_json::to_vec(&short).unwrap(), &p, 1234).is_err(),
            "completed phase cannot finish before its fixed duration"
        );
        let mut overlap = complete.clone();
        overlap["phases"][1]["startedAtMs"] = json!(30000);
        overlap["phases"][1]["endedAtMs"] = json!(60000);
        assert!(
            ControllerObservation::parse(&serde_json::to_vec(&overlap).unwrap(), &p, 1234).is_err(),
            "adjacent completed phases must not overlap"
        );
        let mut early = complete.clone();
        early["phase"] = json!("loaded-history");
        early["phaseIndex"] = json!(1);
        early["phaseStartedAtMs"] = json!(30008);
        early["selectedTaskId"] = json!(HISTORY_TASK);
        early["observation"]["selectedTaskId"] = json!(HISTORY_TASK);
        early["controller"]["workload"] = json!("loaded-history");
        assert!(
            ControllerObservation::parse(&serde_json::to_vec(&early).unwrap(), &p, 1234).is_err(),
            "complete interactive status must cover final streaming phase"
        );
        let mut wrong_start = complete.clone();
        wrong_start["phaseStartedAtMs"] = json!(60013);
        assert!(
            ControllerObservation::parse(&serde_json::to_vec(&wrong_start).unwrap(), &p, 1234)
                .is_err(),
            "final phase start must match the final completed receipt"
        );
        let mut reordered = complete.clone();
        reordered["phases"].as_array_mut().unwrap().swap(0, 1);
        assert!(
            ControllerObservation::parse(&serde_json::to_vec(&reordered).unwrap(), &p, 1234)
                .is_err(),
            "completed phase order must remain fixed"
        );
        complete["phases"].as_array_mut().unwrap().pop();
        assert!(
            ControllerObservation::parse(&serde_json::to_vec(&complete).unwrap(), &p, 1234)
                .is_err(),
            "complete status requires all three completed phase receipts"
        );
    }
}
