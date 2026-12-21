//! Finite fixture-only fresh Code readback. No GPUI, provider or generic command.
use musebench_platform::{
    process::{normal_path, HostLaunch, OwnedHost},
    profile::PilotProfile,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    project_id: String,
    task_id: String,
    text: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    schema_version: u8,
    scope: String,
    route: String,
    fixture_root: String,
    profile: String,
    generation: String,
    prior_pid: u32,
    package_fingerprint: String,
    manifest_sha256: String,
    expected: Vec<Draft>,
    session_id: Option<String>,
    plan_sha256: Option<String>,
    source_sha256: Option<String>,
    source_pid: Option<u32>,
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}
fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}
/// Exactly four option/value pairs; no development downgrade or mixed mode.
pub fn selected(args: &[String]) -> Result<bool, &'static str> {
    if !args.iter().any(|a| a == "--code-readback-fixture") {
        return Ok(false);
    }
    let flags = [
        "--fixture-root",
        "--data-dir",
        "--expected-manifest-sha256",
        "--code-readback-fixture",
    ];
    if args.len() != 8 {
        return Err("exact sealed Code readback options required");
    }
    let mut seen = std::collections::HashSet::new();
    for pair in args.as_chunks::<2>().0 {
        if !flags.contains(&pair[0].as_str())
            || !seen.insert(pair[0].as_str())
            || pair[1].is_empty()
            || pair[1].starts_with("--")
        {
            return Err("invalid Code readback option");
        }
        if pair[0] == "--code-readback-fixture" && pair[1] != "native-headless-v1"
            || pair[0] == "--expected-manifest-sha256" && !hex(&pair[1])
        {
            return Err("invalid sealed Code readback mode");
        }
    }
    Ok(true)
}
fn validate_request(r: &Request, profile: &PilotProfile) -> Result<(), &'static str> {
    if r.schema_version != 1
        || r.scope != "native-code-fresh-readback"
        || !matches!(
            r.route.as_str(),
            "original-foundation" | "current-continuation"
        )
        || r.fixture_root != normal_path(&profile.fixture_root)
        || r.profile != normal_path(&profile.data_dir)
        || !identity(&r.generation)
        || r.prior_pid == 0
        || r.prior_pid == std::process::id()
        || !hex(&r.package_fingerprint)
        || !hex(&r.manifest_sha256)
        || r.expected.len() != 5
    {
        return Err("Code readback request binding rejected");
    }
    for (i, d) in r.expected.iter().enumerate() {
        let task = if i == 0 {
            "fixture-history".to_string()
        } else {
            format!("fixture-stream-{}", i - 1)
        };
        let project = if i == 0 {
            "fixture-project-history".to_string()
        } else {
            format!("fixture-project-stream-{}", i - 1)
        };
        if d.task_id != task || d.project_id != project || d.text.len() > 16000 {
            return Err("fixed bounded Code draft owners required");
        }
        if r.route == "current-continuation" {
            let text = if i == 0 {
                "Continuation close draft 🌙".to_string()
            } else {
                format!("Continuation stream {} café 漢字 🌐", i - 1)
            };
            if d.text != text {
                return Err("frozen continuation draft required");
            }
        }
    }
    if r.route == "original-foundation" {
        if r.session_id.is_some()
            || r.plan_sha256.is_some()
            || r.source_sha256.is_some()
            || r.source_pid.is_some()
        {
            return Err("original readback continuation bindings refused");
        }
    } else if !r.session_id.as_deref().is_some_and(uuid)
        || !r.plan_sha256.as_deref().is_some_and(hex)
        || !r.source_sha256.as_deref().is_some_and(hex)
        || !r.source_pid.is_some_and(|pid| pid > 0)
    {
        return Err("current source binding required");
    }
    Ok(())
}
fn package_binding(
    directory: &std::path::Path,
    r: &Request,
) -> Result<(), Box<dyn std::error::Error>> {
    // validate_launch already checked every file and retains immutable package guards.
    // Independently bind this finite request to that manifest and its full inventory.
    let bytes = std::fs::read(directory.join("manifest.json"))?;
    if hash(&bytes) != r.manifest_sha256 {
        return Err("Code readback manifest mismatch".into());
    }
    let manifest: Value = serde_json::from_slice(&bytes)?;
    let mut files = manifest["files"]
        .as_array()
        .ok_or("package inventory absent")?
        .clone();
    files.push(json!({"path":"manifest.json","bytes":bytes.len(),"sha256":r.manifest_sha256}));
    files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    let mut rows = Vec::new();
    for file in files {
        rows.push(format!(
            "{}\0{}\0{}",
            file["path"].as_str().ok_or("package path absent")?,
            file["bytes"].as_u64().ok_or("package bytes absent")?,
            file["sha256"].as_str().ok_or("package digest absent")?
        ));
    }
    if hash(rows.join("\n").as_bytes()) != r.package_fingerprint {
        return Err("Code readback package fingerprint mismatch".into());
    }
    Ok(())
}
fn remaining(deadline: Instant) -> Result<Duration, &'static str> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or("finite Code readback deadline exceeded")
}
fn read_frame(
    owner: &mut OwnedHost,
    deadline: Instant,
) -> Result<Value, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    loop {
        let chunk = owner
            .read_stdout(remaining(deadline)?)?
            .ok_or("Code readback phase deadline exceeded")?;
        bytes.extend_from_slice(&chunk);
        if bytes.len() > 65536 {
            return Err("Code readback output bound exceeded".into());
        }
        if let Some(end) = bytes.iter().position(|b| *b == b'\n') {
            if end + 1 != bytes.len() {
                return Err("extra Code readback output refused".into());
            }
            return Ok(serde_json::from_slice(&bytes[..end])?);
        }
    }
}
fn exact(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|v| v.len() == keys.len() && v.keys().all(|k| keys.contains(&k.as_str())))
}
fn validate_result(
    v: &Value,
    r: &Request,
    pid: u32,
    request_hash: &str,
) -> Result<(), &'static str> {
    if !exact(
        v,
        &[
            "schemaVersion",
            "kind",
            "requestSha256",
            "pid",
            "generation",
            "profile",
            "packageFingerprint",
            "priorPid",
            "route",
            "sessionId",
            "planSha256",
            "realProviders",
            "drafts",
            "streams",
            "providerRequests",
            "cleanup",
        ],
    ) || v["schemaVersion"] != 1
        || v["kind"] != "code-readback-result"
        || v["requestSha256"] != request_hash
        || v["pid"] != pid
        || v["generation"] != r.generation
        || v["profile"] != r.profile
        || v["packageFingerprint"] != r.package_fingerprint
        || v["priorPid"] != r.prior_pid
        || v["route"] != r.route
        || v["sessionId"] != json!(r.session_id)
        || v["planSha256"] != json!(r.plan_sha256)
        || v["realProviders"] != false
        || v["providerRequests"] != 0
        || v["cleanup"] != json!({"persistenceDrained":true,"ownerReleased":true})
    {
        return Err("actual Code readback result binding/cleanup rejected");
    }
    let drafts = v["drafts"].as_array().ok_or("Code drafts absent")?;
    if drafts.len() != 5 {
        return Err("five actual Code drafts required");
    }
    for (d, e) in drafts.iter().zip(&r.expected) {
        if !exact(d, &["projectId", "taskId", "text", "draftRevision"])
            || d["projectId"] != e.project_id
            || d["taskId"] != e.task_id
            || d["text"] != e.text
            || !d["draftRevision"].as_str().is_some_and(identity)
        {
            return Err("actual Code draft mismatch");
        }
    }
    let streams = v["streams"].as_array().ok_or("Code streams absent")?;
    if r.route == "original-foundation" {
        if !streams.is_empty() {
            return Err("unexpected original stream result");
        }
    } else {
        if streams.len() != 4 {
            return Err("four actual current streams required");
        }
        for (i, s) in streams.iter().enumerate() {
            if !exact(
                s,
                &[
                    "taskId",
                    "bodyId",
                    "textSha256",
                    "utf8Bytes",
                    "matchesFrozen",
                ],
            ) || s["taskId"] != format!("fixture-stream-{i}")
                || s["bodyId"] != format!("runtime:stream-chat-{i}")
                || s["matchesFrozen"] != true
                || !s["textSha256"].as_str().is_some_and(hex)
                || !s["utf8Bytes"]
                    .as_u64()
                    .is_some_and(|n| n > 0 && n <= 1048576)
            {
                return Err("actual current stream result mismatch");
            }
        }
    }
    Ok(())
}
pub fn run(
    profile: Arc<PilotProfile>,
    directory: PathBuf,
    node: PathBuf,
) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = profile.read_code_readback_request()?;
    let request_hash = hash(&bytes);
    let request: Request = serde_json::from_slice(&bytes)?;
    validate_request(&request, &profile)?;
    package_binding(&directory, &request)?;
    let mut owner = OwnedHost::launch_code_readback_fixture(
        profile.clone(),
        HostLaunch {
            node_exe: node,
            helper_exe: directory.join("native/bin/MuseBenchJob.exe"),
            host_script: directory.join("src/compat/rust-host.mjs"),
            working_dir: directory,
            generation: request.generation.clone(),
            timeout: Some(Duration::from_secs(165)),
        },
        &request_hash,
    )?;
    let outcome = (|| -> Result<(), Box<dyn std::error::Error>> {
        let child = owner.root_pid().ok_or("actual Code child PID missing")?;
        if child == request.prior_pid || child == std::process::id() {
            return Err("fresh Code child identity required".into());
        }
        let hello = read_frame(&mut owner, Instant::now() + Duration::from_secs(120))?;
        if !exact(
            &hello,
            &[
                "schemaVersion",
                "kind",
                "pid",
                "generation",
                "requestSha256",
            ],
        ) || hello["schemaVersion"] != 1
            || hello["kind"] != "code-readback-awaiting-read"
            || hello["pid"] != child
            || hello["generation"] != request.generation
            || hello["requestSha256"] != request_hash
        {
            return Err("actual paused Code child identity mismatch".into());
        }
        // ALL Node checks and native launch validation precede this single marker.
        // The source child is paused before controller construction so the outer
        // observer can bind both actual PID+creation identities before admission.
        let deadline = Instant::now() + Duration::from_secs(45);
        println!(
            "{}",
            json!({"schemaVersion":1,"kind":"native-code-readback-ready","nativePid":std::process::id(),"controllerPid":child,"generation":request.generation,"profile":request.profile,"manifestSha256":request.manifest_sha256,"packageFingerprint":request.package_fingerprint,"priorPid":request.prior_pid,"requestSha256":request_hash})
        );
        std::io::stdout().flush()?;
        loop {
            remaining(deadline)?;
            if let Some(bytes) = profile.read_code_readback_admission()? {
                let admission: Value = serde_json::from_slice(&bytes)?;
                if !exact(
                    &admission,
                    &[
                        "schemaVersion",
                        "command",
                        "requestSha256",
                        "nativePid",
                        "controllerPid",
                        "generation",
                    ],
                ) || admission["schemaVersion"] != 1
                    || admission["command"] != "read"
                    || admission["requestSha256"] != request_hash
                    || admission["nativePid"] != std::process::id()
                    || admission["controllerPid"] != child
                    || admission["generation"] != request.generation
                {
                    return Err("one exact parent read admission required".into());
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        remaining(deadline)?;
        owner.write_frame(b"read\n")?;
        let mut result = read_frame(&mut owner, deadline)?;
        validate_result(&result, &request, child, &request_hash)?;
        // Reject trailing output. A normal terminal disconnect is checked again
        // against the helper's exact zero-exit/empty-Job receipt below.
        match owner.read_stdout(remaining(deadline)?) {
            Ok(Some(_)) => return Err("extra Code result output refused".into()),
            Ok(None) => return Err("Code child close deadline exceeded".into()),
            Err(_) => {}
        }
        let cleanup = owner.confirm_normal_exit(remaining(deadline)?)?;
        if cleanup.root_exit != Some(0)
            || cleanup.helper_exit != 0
            || cleanup.active_processes != 0
            || cleanup.reason != "rootExit"
        {
            return Err("normal Code owner cleanup required".into());
        }
        result["nativePid"] = json!(std::process::id());
        result["nativeCleanup"] = json!({"normalExit":true,"cleanupConfirmed":true});
        remaining(deadline)?;
        profile.write_code_readback_result(&serde_json::to_vec(&result)?)?;
        remaining(deadline)?;
        Ok(())
    })();
    match outcome {
        Ok(()) => Ok(()),
        Err(error) if owner.cleanup_confirmed() => Err(error),
        Err(error) => match owner.stop_fenced() {
            Ok(_) => Err(error),
            Err(cleanup) => Err(format!(
                "{error}; Code process cleanup could not be confirmed: {cleanup}"
            ).into()),
        },
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn args() -> Vec<String> {
        [
            "--fixture-root",
            "C:/fixture",
            "--data-dir",
            "C:/fixture/profiles/a",
            "--expected-manifest-sha256",
            &"a".repeat(64),
            "--code-readback-fixture",
            "native-headless-v1",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
    #[test]
    fn finite_cli_refuses_mixed_or_duplicate_modes() {
        assert_eq!(selected(&args()), Ok(true));
        assert_eq!(selected(&[]), Ok(false));
        for extra in [
            "--allow-fixture-development",
            "--benchmark-plan",
            "--continuation-fixture",
        ] {
            let mut a = args();
            a.push(extra.into());
            assert!(selected(&a).is_err());
        }
        let mut duplicate = args();
        duplicate[0] = "--data-dir".into();
        assert!(selected(&duplicate).is_err());
        let mut arbitrary = args();
        arbitrary[7] = "arbitrary-script.mjs".into();
        assert!(selected(&arbitrary).is_err());
    }
    #[test]
    fn request_and_result_reject_unknown_execution_fields() {
        assert!(serde_json::from_value::<Request>(json!({"script":"evil.mjs"})).is_err());
        assert!(!exact(
            &json!({"kind":"code-readback-result","script":"evil.mjs"}),
            &["kind"]
        ));
        assert!(!identity("arbitrary/path"));
        assert!(!hex("foreign"));
    }
}
