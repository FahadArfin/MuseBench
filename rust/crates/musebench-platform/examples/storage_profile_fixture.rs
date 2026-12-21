//! Host-private bounded JSON-lines adapter for disposable fixture tests only.
use musebench_platform::storage::{
    FixtureCapability, JournalStage, LeaseMode, ProfileLease, ProfileSnapshotHost, StorageError,
};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
    sync::Arc,
};
fn main() {
    if let Err(e) = run() {
        eprintln!("{}", e.0);
        std::process::exit(1);
    }
}
fn run() -> Result<(), StorageError> {
    let root = std::env::args().nth(1).ok_or(StorageError("INVALID"))?;
    if std::env::args().nth(2).as_deref() == Some("--copy-closed-code") {
        let destination = std::env::args().nth(3).ok_or(StorageError("INVALID"))?;
        if std::env::args().len() != 4 { return Err(StorageError("INVALID")); }
        let receipt = musebench_platform::storage::clone_closed_code(Path::new(&root), Path::new(&destination))?;
        println!("{receipt}");
        return Ok(());
    }
    let owner = Arc::new(ProfileLease::acquire(
        FixtureCapability::open(Path::new(&root))?,
        LeaseMode::Snapshot,
    )?);
    let recovery_only = std::env::args().nth(2).as_deref() == Some("--journal-recovery");
    let mut host = if recovery_only {
        None
    } else {
        Some(ProfileSnapshotHost::new(owner.clone())?)
    };
    let mut journal_stages = std::collections::HashMap::<String, JournalStage>::new();
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut stdout = io::stdout().lock();
    loop {
        let mut bytes = Vec::new();
        let count = input
            .by_ref()
            .take(1024 * 1024 + 1)
            .read_until(b'\n', &mut bytes)
            .map_err(|_| StorageError("IO"))?;
        if count == 0 {
            break;
        }
        if count > 1024 * 1024 {
            return Err(StorageError("INVALID"));
        }
        let result: Result<serde_json::Value, StorageError> = (|| {
            let v: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|_| StorageError("INVALID"))?;
            let data = match v["op"].as_str().ok_or(StorageError("INVALID"))? {
                "journalStage" | "openJournalStage" => {
                    if recovery_only && v["op"] == "journalStage" {
                        return Err(StorageError("UNSUPPORTED"));
                    }
                    if journal_stages.len() >= 128 {
                        return Err(StorageError("INVALID"));
                    }
                    let stage = if v["op"] == "journalStage" {
                        JournalStage::new(owner.clone())?
                    } else {
                        JournalStage::reopen(
                            owner.clone(),
                            v["stageId"].as_str().ok_or(StorageError("INVALID"))?,
                        )?
                    };
                    let mut nonce = [0u8; 16];
                    getrandom::fill(&mut nonce).map_err(|_| StorageError("IO"))?;
                    let token: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
                    let data = serde_json::json!({"token":token,"directory":stage.path(),"stageId":stage.stage_id()});
                    journal_stages.insert(token, stage);
                    data
                }
                "verifyJournalStage"
                | "journalDirectory"
                | "pinJournalSource"
                | "interruptJournalStage" => {
                    let stage = journal_stages
                        .get_mut(v["token"].as_str().ok_or(StorageError("INVALID"))?)
                        .ok_or(StorageError("STALE_OWNER"))?;
                    match v["op"].as_str().unwrap() {
                        "journalDirectory" => stage
                            .directory(v["relative"].as_str().ok_or(StorageError("INVALID"))?)?,
                        "pinJournalSource" => stage
                            .pin_source(v["stageId"].as_str().ok_or(StorageError("INVALID"))?)?,
                        "interruptJournalStage" => {
                            stage.verify()?;
                            std::process::exit(86);
                        }
                        _ => stage.verify()?,
                    }
                    serde_json::json!({})
                }
                "verify" => serde_json::to_value(if let Some(host) = host.as_ref() {
                    host.verify()?
                } else {
                    owner.verify()?;
                    owner.receipt()
                })
                .unwrap(),
                "stage" => {
                    serde_json::json!({"directory":host.as_mut().ok_or(StorageError("UNSUPPORTED"))?.create_stage(v["maxBytes"].as_u64().unwrap_or(16*1024*1024*1024))?})
                }
                "capture" => serde_json::to_value(
                    host.as_mut()
                        .ok_or(StorageError("UNSUPPORTED"))?
                        .capture()?,
                )
                .unwrap(),
                "verifyCapture" => {
                    host.as_ref()
                        .ok_or(StorageError("UNSUPPORTED"))?
                        .verify_capture()?;
                    serde_json::json!({})
                }
                "complete" => {
                    serde_json::json!({"manifestSha256":host.as_mut().ok_or(StorageError("UNSUPPORTED"))?.complete(v["manifest"].as_str().ok_or(StorageError("INVALID"))?)?})
                }
                _ => return Err(StorageError("INVALID")),
            };
            Ok(data)
        })();
        let response = match result {
            Ok(data) => serde_json::json!({"ok":true,"data":data}),
            Err(e) => serde_json::json!({"ok":false,"code":e.0}),
        };
        let encoded = serde_json::to_vec(&response).unwrap();
        if encoded.len() > 1024 * 1024 {
            return Err(StorageError("INVALID"));
        }
        stdout
            .write_all(&encoded)
            .and_then(|_| stdout.write_all(b"\n"))
            .and_then(|_| stdout.flush())
            .map_err(|_| StorageError("IO"))?;
    }
    Ok(())
}
