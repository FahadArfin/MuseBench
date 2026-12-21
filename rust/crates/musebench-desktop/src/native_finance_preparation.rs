//! Explicit pre-GPUI fixture preparation, using the sole host and native key lane.
use crate::{
    app_control,
    finance_service::{FinanceEvent, FinanceServiceError, FinanceServiceHandle, FinanceUiIntent},
    host_service::{HostConfig, HostOwner},
    native_file_io::{upload_held_file, FileIoReceipt},
};
use musebench_platform::{process::normal_path, profile::PilotProfile};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Plan {
    schema_version: u8,
    scope: String,
    target: String,
    providers: bool,
    workload: String,
    profile: PathBuf,
    csv_sha256: String,
    source_sha256: String,
}
fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn safe_failure(error: &FinanceServiceError) -> &'static str {
    match error {
        FinanceServiceError::Busy => "busy",
        FinanceServiceError::Closed => "closed",
        FinanceServiceError::Stale => "stale",
        FinanceServiceError::Rejected => "rejected",
        FinanceServiceError::Unavailable => "unavailable",
        FinanceServiceError::Unknown => "unknown",
        FinanceServiceError::Message(_) => "source-error-redacted",
    }
}
fn request(
    service: &FinanceServiceHandle,
    request: FinanceUiIntent,
    stage: &'static str,
) -> Result<Value, String> {
    let ticket = service
        .try_native(request)
        .map_err(|error| format!("preparation {stage} admission {}", safe_failure(&error)))?;
    let deadline = Instant::now() + Duration::from_secs(if stage == "v3-protected-import" { 65 } else { 60 });
    loop {
        for event in service.poll() {
            if let FinanceEvent::Completed {
                ticket: done,
                result,
            } = event
            {
                if done == ticket {
                    return result.map_err(|error| {
                        format!("preparation {stage} source {}", safe_failure(&error))
                    });
                }
            }
        }
        if Instant::now() >= deadline {
            return Err("preparation outcome unknown; do not replay".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn fenced_preparation_error(error: &str) -> String {
    format!("{error}; source outcome and cleanup remain unconfirmed; do not replay")
}

pub fn run(
    profile: Arc<PilotProfile>,
    directory: PathBuf,
    node: PathBuf,
    generation: String,
) -> Result<(), Box<dyn std::error::Error>> {
    let plan_bytes = profile.read_finance_preparation_plan()?;
    let plan: Plan = serde_json::from_slice(&plan_bytes)?;
    let plan_sha256 = format!("{:x}", Sha256::digest(&plan_bytes));
    if plan.schema_version != 1
        || plan.scope != "current-continuation-preparation"
        || plan.target != "native"
        || plan.providers
        || plan.workload != "finance"
        || plan.profile != normal_path(&profile.data_dir)
        || !hash(&plan.csv_sha256)
        || !hash(&plan.source_sha256)
    {
        return Err("invalid fixed native preparation plan".into());
    }
    let mut csv = profile.open_finance_preparation_csv()?;
    // Verify the original held source before any source owner is opened.
    use std::io::{Read, Seek};
    let mut digest = Sha256::new();
    let mut bytes = [0u8; 32768];
    loop {
        let n = csv.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        digest.update(&bytes[..n]);
    }
    bytes.fill(0);
    csv.rewind()?;
    if format!("{:x}", digest.finalize()) != plan.csv_sha256 {
        return Err("fixed native CSV hash mismatch".into());
    }
    let (control, _requests) = app_control::channel(generation.clone());
    let mut owner = HostOwner::launch_finance_preparation_fixture(
        profile,
        HostConfig {
            directory,
            node,
            generation,
        },
        control,
    )?;
    let result = (|| -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !owner.handle.is_ready() {
            if owner.handle.is_closed() || Instant::now() >= deadline {
                return Err("preparation host unavailable".into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let finance = owner
            .handle
            .new_finance_channel()
            .map_err(|_| "preparation Finance unavailable")?;
        let summary = request(
            &finance,
            FinanceUiIntent::PreparationBind {
                plan_sha256: plan_sha256.clone(),
            },
            "binding",
        )?;
        if summary != json!({"revision":0,"preparation":true,"planSha256":plan_sha256}) {
            return Err("preparation source identity rejected".into());
        }
        let files = owner
            .handle
            .new_file_channel()
            .map_err(|_| "preparation file lane unavailable")?;
        files.register(json!({"domain":"finance","sourceChannel":finance.namespace().ok_or("preparation namespace unavailable")?,"windowId":"native-finance-preparation","documentEpoch":1,"sourceRevision":0,"itemId":null})).map_err(|_|"preparation registration rejected")?;
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(|| true);
        let receipt = upload_held_file(
            &mut csv,
            &files,
            "financeCsv",
            "finance.csv".into(),
            &current,
            &AtomicBool::new(false),
        )
        .map_err(|_| "preparation CSV upload failed or unknown")?;
        let FileIoReceipt::Imported { grant } = receipt else {
            return Err("preparation import receipt rejected".into());
        };
        let prepared = request(
            &finance,
            FinanceUiIntent::PrepareFixture {
                grant,
                plan_sha256: plan_sha256.clone(),
            },
            "protected-import",
        )?;
        if prepared["schemaVersion"] != 1
            || prepared["target"] != "native"
            || prepared["owner"]["status"] != "closed"
            || prepared["observed"]["count"] != 10000
        {
            return Err("protected preparation receipt rejected".into());
        }
        files
            .revoke()
            .map_err(|_| "preparation file cleanup unknown")?;
        finance.close();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let status = finance
                .close_status()
                .ok_or("preparation Finance close state unavailable")?;
            if status.persistence_drained() {
                break;
            }
            if status.unknown || status.failed || status.disconnected || Instant::now() >= deadline
            {
                return Err(
                    "preparation Finance persistence/revocation remains unconfirmed; do not replay"
                        .into(),
                );
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(files);
        drop(finance);
        Ok(())
    })();
    // A failed/unknown admitted preparation cannot request optimistic normal
    // shutdown/profile release. Existing HostOwner destruction is forced and
    // the outer owned supervisor retains that abnormal lifecycle evidence.
    if let Err(error) = result {
        let _cleanup = owner.abort_unknown();
        return Err(fenced_preparation_error(&error).into());
    }
    let cleanup = owner.shutdown();
    if !cleanup.fully_confirmed() {
        return Err("preparation shutdown unconfirmed".into());
    }
    Ok(())
}

/// Fixed source-only V3 preparation. The stdout terminal record is emitted by
/// this original Rust root only after the original actor, Job and profile drain.
#[cfg(windows)]
pub fn run_v3(
    profile: Arc<PilotProfile>, directory: PathBuf, node: PathBuf,
    generation: String, nonce: String,
) -> Result<(), Box<dyn std::error::Error>> {
    use musebench_platform::process::{HostLaunch, OwnedHost};
    let bytes = profile.read_v3_preparation_plan()?;
    let plan: Value = serde_json::from_slice(&bytes)?;
    let fields = ["schemaVersion","scope","sessionId","target","sourceSha256","recipeSha256","profile","profileId","providers","batches"];
    if !plan.as_object().is_some_and(|m| m.len()==fields.len() && fields.iter().all(|k|m.contains_key(*k)))
        || plan["schemaVersion"] != 3 || plan["scope"] != "continuation-source-preparation-v3"
        || plan["target"] != "native" || plan["providers"] != false
        || plan["profile"] != normal_path(&profile.data_dir)
        || plan["profileId"] != "work-finance-active120"
        || !plan["sourceSha256"].as_str().is_some_and(hash)
        || !plan["recipeSha256"].as_str().is_some_and(hash)
        || nonce.len()!=36 || !nonce.bytes().enumerate().all(|(i,b)| if [8,13,18,23].contains(&i) {b==b'-'} else {b.is_ascii_digit()||(b'a'..=b'f').contains(&b)}) {
        return Err("invalid fixed native V3 preparation plan".into());
    }
    let plan_sha256=format!("{:x}",Sha256::digest(&bytes));
    let (control, _requests)=app_control::channel(generation.clone());
    let launch=HostLaunch { node_exe:node, helper_exe:directory.join("native/bin/MuseBenchJob.exe"),
        working_dir:directory.clone(), host_script:directory.join("src/compat/rust-host.mjs"),
        generation:generation.clone(), timeout:None };
    let host=OwnedHost::launch_protocol2_finance_preparation_v3_fixture(profile.clone(),launch)?;
    let mut owner=HostOwner::adopt_owned(host,generation,control).map_err(|_| "V3 host adoption rejected")?;
    let result=(|| -> Result<(Value,(u32,u64),Value),String> {
        let deadline=Instant::now()+Duration::from_secs(15);
        while !owner.handle.is_ready() {
            if owner.handle.is_closed() || Instant::now()>=deadline {return Err("V3 preparation host unavailable".into());}
            std::thread::sleep(Duration::from_millis(5));
        }
        let finance=owner.handle.new_finance_channel().map_err(|_|"V3 Finance unavailable")?;
        let bound=request(&finance,FinanceUiIntent::PreparationBind {plan_sha256:plan_sha256.clone()},"binding")?;
        if bound != json!({"revision":0,"preparation":true,"planSha256":plan_sha256}) {return Err("V3 binding rejected".into());}
        let local=request(&finance,FinanceUiIntent::PrepareFixtureV3 {plan_sha256:plan_sha256.clone(),nonce:nonce.clone()},"v3-protected-import")?;
        let closed:Value=serde_json::from_slice(&profile.read_v3_finance_closed().map_err(|_|"V3 closed receipt unavailable")?).map_err(|_|"V3 closed receipt invalid")?;
        let child=owner.preparation_v3_child_identity().map_err(|_|"V3 original child identity unavailable")?;
        let lock=profile.v3_retained_lock_identity().map_err(|_|"V3 original profile lock unavailable")?;
        let lock_value=closed["owner"]["nativeLockIdentity"].clone();
        if closed["owner"]["pid"].as_u64()!=Some(u64::from(child.0)) || closed["owner"]["nonce"]!=nonce
            || closed["receipt"]!=local["receipt"] || closed["binding"]["planSha256"]!=plan_sha256
            || lock_value["ino"].as_str().and_then(|v|v.parse::<u64>().ok())!=Some(lock.1) {
            return Err("V3 source, retained child or lock identity differs".into());
        }
        finance.close();let deadline=Instant::now()+Duration::from_secs(15);
        loop { let status=finance.close_status().ok_or("V3 Finance close unavailable")?;
            if status.persistence_drained(){break;}
            if status.unknown||status.failed||status.disconnected||Instant::now()>=deadline{return Err("V3 Finance close unknown".into());}
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok((local,child,lock_value))
    })();
    let (local,child,lock_identity)=match result {Ok(v)=>v,Err(e)=>{let _=owner.abort_unknown();return Err(fenced_preparation_error(&e).into());}};
    if !owner.shutdown().fully_confirmed(){return Err("V3 host shutdown unconfirmed".into());}
    drop(owner);drop(profile);
    println!("{}",serde_json::to_string(&json!({"status":"native-v3-root-closed-awaiting-parent","receipt":local["receipt"],"runtimeAuthority":false,"rootJoin":{"nonce":nonce,"rootPid":std::process::id(),"childPid":child.0,"childCreationFileTimeUtc":child.1.to_string(),"lockIdentity":lock_identity}}))?);
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn preparation_error_reports_fenced_unknown_outcome() {
        let error = super::fenced_preparation_error("binding rejected");
        assert!(error.contains("binding rejected"));
        assert!(error.contains("unconfirmed"));
        assert!(error.contains("do not replay"));
    }
    use super::*;
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        io::{Read, Seek, Write},
    };
    #[test]
    fn isolated_native_preparation_uses_actual_dpapi_durable_readback_and_joins_owners() {
        let directory =
            std::fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .unwrap();
        let root = directory
            .join("artifacts/rust-file-consumers")
            .join(format!(
                "native-prep-{}-{}",
                std::process::id(),
                app_control::now_ms()
            ));
        fs::create_dir_all(root.join("profiles/preparation")).unwrap();
        fs::create_dir(root.join("work-golden")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile =
            Arc::new(PilotProfile::open(&root, &root.join("profiles/preparation")).unwrap());
        let mut csv = String::from("date,merchant,amount\n");
        for i in 0..10000 {
            csv.push_str(&format!("2026-11-06,Native synthetic {i},1.00\n"));
        }
        fs::write(root.join("work-golden/finance.csv"), csv.as_bytes()).unwrap();
        let plan = json!({"schemaVersion":1,"scope":"current-continuation-preparation","target":"native","providers":false,"workload":"finance","profile":normal_path(&profile.data_dir),"csvSha256":format!("{:x}",Sha256::digest(csv.as_bytes())),"sourceSha256":"a".repeat(64)});
        fs::write(
            profile.data_dir.join("continuation-prepare-plan.json"),
            serde_json::to_vec(&plan).unwrap(),
        )
        .unwrap();
        // A private retained spool is removed on exact handle close and never
        // changes any picker-approved destination during staging or rejection.
        let mut spool = profile.create_work_export_spool().unwrap();
        spool.write_all(b"spool exact bytes").unwrap();
        spool.rewind().unwrap();
        let mut copied = Vec::new();
        spool.read_to_end(&mut copied).unwrap();
        assert_eq!(copied, b"spool exact bytes");
        drop(spool);
        assert!(!fs::read_dir(&profile.data_dir).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".native-work-export-")));
        let node = directory.join("artifacts/rust-migration/runtime-download/node.exe");
        run(
            profile.clone(),
            directory,
            node,
            "native-preparation-test".into(),
        )
        .unwrap();
        let receipt: Value = serde_json::from_slice(
            &fs::read(profile.data_dir.join("continuation-prepare-result.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(receipt["observed"]["count"], 10000);
        assert_eq!(receipt["owner"]["status"], "closed");
        let protected = fs::read(profile.data_dir.join("finance/finance.bin")).unwrap();
        assert_eq!(&protected[..4], b"MBFE");
        assert!(!protected
            .windows(b"Native synthetic".len())
            .any(|bytes| bytes == b"Native synthetic"));
        for absent in [
            "musebench.sqlite",
            "work",
            "workspaces",
            ".rust-host-owner.json",
            ".rust-profile-owner.json",
        ] {
            assert!(
                !profile.data_dir.join(absent).exists(),
                "unexpected normal controller or retained owner: {absent}"
            );
        }
        drop(profile);
        fs::remove_dir_all(root).unwrap();
    }
}
