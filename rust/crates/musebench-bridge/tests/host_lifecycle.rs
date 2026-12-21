#![cfg(windows)]
use musebench_bridge::{HostClient, HostError};
use musebench_core::protocol::*;
use musebench_platform::{
    process::{HostLaunch, OwnedHost},
    profile::PilotProfile,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}
fn node() -> PathBuf {
    repo().join("artifacts/rust-migration/runtime-download/node.exe")
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "musebench-rust-bridge-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(root.join("project/note.txt"), "Synthetic Rust fixture").unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        Self(root)
    }
    fn profile(&self) -> Arc<PilotProfile> {
        Arc::new(PilotProfile::open(&self.0, &self.0.join("profiles/run")).unwrap())
    }
    fn launch(&self, script: PathBuf, generation: &str) -> HostLaunch {
        HostLaunch {
            node_exe: node(),
            helper_exe: repo().join("native/bin/MuseBenchJob.exe"),
            working_dir: repo(),
            host_script: script,
            generation: generation.into(),
            timeout: None,
        }
    }
    fn worker(&self, body: &str) -> PathBuf {
        let script = self.0.join("worker.mjs");
        fs::write(&script, body).unwrap();
        script
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn actual_host_negotiates_drains_and_sidecars_do_not_outlive_confirmed_cleanup() {
    let f = Fixture::new();
    let profile = f.profile();
    let host = OwnedHost::launch(
        profile.clone(),
        f.launch(repo().join("src/compat/rust-host.mjs"), "lifecycle-a"),
    )
    .unwrap();
    assert!(f.0.join("profiles/run/.rust-profile-owner.json").exists());
    assert!(OwnedHost::launch(
        profile.clone(),
        f.launch(repo().join("src/compat/rust-host.mjs"), "duplicate")
    )
    .is_err());
    let mut client = HostClient::connect(host, Duration::from_secs(8)).unwrap();
    let HostResponse::Snapshot(snapshot) =
        client.request(HostRequest::SnapshotRead(Empty {})).unwrap()
    else {
        panic!()
    };
    assert!(snapshot.projects.is_empty());
    let receipt = client.shutdown().unwrap();
    assert!(receipt.persistence_drained);
    assert!(client.cleanup_confirmed());
    assert!(!f.0.join("profiles/run/.rust-profile-owner.json").exists());
    assert!(!f.0.join("profiles/run/.rust-host-owner.json").exists());
    let host = OwnedHost::launch(
        profile,
        f.launch(repo().join("src/compat/rust-host.mjs"), "lifecycle-b"),
    )
    .unwrap();
    HostClient::connect(host, Duration::from_secs(8))
        .unwrap()
        .shutdown()
        .unwrap();
}

#[test]
fn committed_save_missing_receipt_is_unknown_then_explicit_recovery_never_replays() {
    let f = Fixture::new();
    let profile = f.profile();
    let host_url = format!(
        "file:///{}",
        repo()
            .join("src/compat/rust-host.mjs")
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('\\', "/")
    );
    let adapter_url = format!(
        "file:///{}",
        repo()
            .join("src/compat/rust-host-adapter.mjs")
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('\\', "/")
    );
    let script=f.worker(&format!(r#"
import path from 'node:path'; import {{writeFile}} from 'node:fs/promises';
import {{openFixtureController,createRustHost}} from {host_url:?};
import {{createRustHostAdapter}} from {adapter_url:?};
const a=process.argv.slice(2), fixtureRoot=a[a.indexOf('--fixture-root')+1],dataDir=a[a.indexOf('--data-dir')+1],generation=a[a.indexOf('--generation')+1];
const h=await openFixtureController({{fixtureRoot,dataDir,generation,ownerCapability:process.env.MUSEBENCH_RUST_OWNER_CAPABILITY}});
for(const action of [{{type:'openProject',path:path.join(fixtureRoot,'project')}},{{type:'newTask',request:'Durability fixture',mode:'manual'}}]){{const s=await h.controller.dispatch(action);if(s.error)throw Error(s.error);}}
const adapter=createRustHostAdapter({{controller:h.controller,generation}});
createRustHost({{generation,input:process.stdin,output:process.stdout,adapter:{{...adapter,async draftSave(input){{await adapter.draftSave(input);await writeFile(path.join(fixtureRoot,'committed.json'),JSON.stringify({{text:input.text}}));await new Promise(()=>{{}});}},async close(){{await adapter.close();await h.close();}}}}}});
"#));
    let host = OwnedHost::launch(profile.clone(), f.launch(script, "commit-a")).unwrap();
    let mut client = HostClient::connect(host, Duration::from_secs(2)).unwrap();
    let HostResponse::Snapshot(snapshot) =
        client.request(HostRequest::SnapshotRead(Empty {})).unwrap()
    else {
        panic!()
    };
    let draft = snapshot
        .drafts
        .iter()
        .find(|d| d.task_id.is_some())
        .unwrap();
    let save = DraftSave {
        project_id: draft.project_id.clone(),
        task_id: draft.task_id.clone(),
        text: "Durable Rust 🧭 before missing receipt".into(),
        expected_draft_revision: draft.draft_revision.clone(),
    };
    let id = client
        .begin_request(HostRequest::DraftSave(save.clone()))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !f.0.join("committed.json").exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    client.abort_owned().unwrap();
    assert!(matches!(
        client.receive(&id),
        Err(HostError::UnknownOutcome)
    ));
    assert!(client.cleanup_confirmed());
    drop(client);
    let host = OwnedHost::launch(
        profile,
        f.launch(repo().join("src/compat/rust-host.mjs"), "commit-b"),
    )
    .unwrap();
    let mut recovered = HostClient::connect(host, Duration::from_secs(8)).unwrap();
    let HostResponse::Snapshot(snapshot) = recovered
        .request(HostRequest::SnapshotRead(Empty {}))
        .unwrap()
    else {
        panic!()
    };
    let draft = snapshot
        .drafts
        .iter()
        .find(|d| d.project_id == save.project_id && d.task_id == save.task_id)
        .unwrap();
    assert_eq!(draft.text, save.text);
    assert!(matches!(
        recovered.request(HostRequest::DraftSave(save)),
        Err(HostError::Conflict)
    ));
    recovered.shutdown().unwrap();
    assert!(f.0.join("committed.json").exists());
}

#[test]
fn owned_child_grandchild_timeout_leaves_unrelated_sentinel_alive() {
    let f = Fixture::new();
    let profile = f.profile();
    let sentinel_script = f.0.join("sentinel.mjs");
    fs::write(&sentinel_script, "setInterval(()=>{},1000)").unwrap();
    let mut sentinel = Command::new(node())
        .arg(&sentinel_script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let script=f.worker(r#"import {spawn} from 'node:child_process';import {writeFileSync} from 'node:fs';import path from 'node:path';
const a=process.argv.slice(2), root=a[a.indexOf('--fixture-root')+1];
const child=spawn(process.execPath,['-e',`const {spawn}=require('node:child_process');const c=spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{detached:true,stdio:'ignore'});require('node:fs').writeFileSync(process.argv[1],JSON.stringify({child:process.pid,grandchild:c.pid}));setInterval(()=>{},1000)`,path.join(root,'pids.json')],{detached:true,stdio:'ignore'});setInterval(()=>{},1000);"#);
    let mut launch = f.launch(script, "tree-timeout");
    launch.timeout = Some(Duration::from_millis(1200));
    let mut host = OwnedHost::launch(profile, launch).unwrap();
    let receipt = host.confirm_exit(Duration::from_secs(8)).unwrap();
    assert_eq!(receipt.reason, "timeout");
    assert!(receipt.root_exit.is_some());
    assert_eq!(receipt.active_processes, 0);
    let pids: serde_json::Value =
        serde_json::from_slice(&fs::read(f.0.join("pids.json")).unwrap()).unwrap();
    for key in ["child", "grandchild"] {
        assert!(!process_alive(pids[key].as_u64().unwrap() as u32));
    }
    assert!(sentinel.try_wait().unwrap().is_none());
    sentinel.kill().unwrap();
    sentinel.wait().unwrap();
}
fn process_alive(pid: u32) -> bool {
    Command::new(node())
        .args([
            "-e",
            "try{process.kill(Number(process.argv[1]),0);process.exit(0)}catch{process.exit(1)}",
            &pid.to_string(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success()
}

#[test]
fn parent_death_kills_owned_tree_and_stale_sidecar_fences_replacement() {
    let f = Fixture::new();
    f.worker(r#"import {spawn} from 'node:child_process';import path from 'node:path';
const a=process.argv.slice(2),root=a[a.indexOf('--fixture-root')+1];
spawn(process.execPath,['-e',`const {spawn}=require('node:child_process');const c=spawn(process.execPath,['-e','setInterval(()=>{},1000)'],{detached:true,stdio:'ignore'});require('node:fs').writeFileSync(process.argv[1],JSON.stringify({root:Number(process.argv[2]),child:process.pid,grandchild:c.pid}));setInterval(()=>{},1000)`,path.join(root,'pids.json'),String(process.pid)],{detached:true,stdio:'ignore'});setInterval(()=>{},1000);"#);
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "parent_death_entry"])
        .env("MUSEBENCH_TEST_PARENT_DEATH_ROOT", &f.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !f.0.join("pids.json").exists() {
        assert!(Instant::now() < deadline, "parent/worker failed to start");
        std::thread::sleep(Duration::from_millis(10));
    }
    parent.kill().unwrap();
    parent.wait().unwrap();
    let pids: serde_json::Value =
        serde_json::from_slice(&fs::read(f.0.join("pids.json")).unwrap()).unwrap();
    loop {
        if ["root", "child", "grandchild"]
            .iter()
            .all(|k| !process_alive(pids[k].as_u64().unwrap() as u32))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "owned descendant survived parent death"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let profile = f.profile();
    assert!(OwnedHost::launch(
        profile,
        f.launch(
            repo().join("src/compat/rust-host.mjs"),
            "replacement-fenced"
        )
    )
    .is_err());
    assert!(f.0.join("profiles/run/.rust-profile-owner.json").exists());
}

#[test]
#[ignore = "entry point invoked by parent-death integration test"]
fn parent_death_entry() {
    let f = Fixture(PathBuf::from(
        std::env::var_os("MUSEBENCH_TEST_PARENT_DEATH_ROOT").unwrap(),
    ));
    let host = OwnedHost::launch(
        f.profile(),
        f.launch(f.0.join("worker.mjs"), "parent-death"),
    )
    .unwrap();
    std::hint::black_box(&host);
    loop {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn cleanup_proof_tamper_retains_os_lease_and_sidecar_fence() {
    let f = Fixture::new();
    let profile = f.profile();
    let host = OwnedHost::launch(
        profile.clone(),
        f.launch(repo().join("src/compat/rust-host.mjs"), "fence-a"),
    )
    .unwrap();
    let mut client = HostClient::connect(host, Duration::from_secs(8)).unwrap();
    let sidecar = f.0.join("profiles/run/.rust-profile-owner.json");
    let mut proof: serde_json::Value =
        serde_json::from_slice(&fs::read(&sidecar).unwrap()).unwrap();
    proof["generation"] = serde_json::json!("tampered");
    fs::write(&sidecar, proof.to_string()).unwrap();
    assert!(matches!(
        client.abort_owned(),
        Err(HostError::UnknownOutcome)
    ));
    assert!(!client.cleanup_confirmed());
    assert!(sidecar.exists());
    drop(client);
    drop(profile);
    assert!(PilotProfile::open(&f.0, &f.0.join("profiles/run")).is_err());
}

#[test]
fn actual_maximum_binary_frame_is_paced_through_helper_and_unknown_fields_reject() {
    let f = Fixture::new();
    let mut host = OwnedHost::launch(
        f.profile(),
        f.launch(repo().join("src/compat/rust-host.mjs"), "max-frame"),
    )
    .unwrap();
    // Complete negotiation before stressing stdin; ready means assigned/resumed,
    // not that the controller has finished importing and attached its stdin reader.
    host.write_frame(&musebench_bridge::encode_frame(&serde_json::json!({"protocol":1,"generation":"max-frame","requestId":"hello","kind":"request","method":"hello","params":{}})).unwrap()).unwrap();
    let mut hello_decoder = musebench_bridge::FrameDecoder::default();
    loop {
        if let Some(bytes) = host.read_stdout(Duration::from_secs(8)).unwrap() {
            let values = hello_decoder.push(&bytes).unwrap();
            if !values.is_empty() {
                assert!(values[0]["result"].is_object());
                break;
            }
        }
    }
    let mut request = serde_json::json!({"protocol":1,"generation":"max-frame","requestId":"max","kind":"request","method":"hello","params":{"padding":""}});
    let base = serde_json::to_vec(&request).unwrap().len();
    request["params"]["padding"] = serde_json::json!("x".repeat(1_048_576 - base));
    let frame = musebench_bridge::encode_frame(&request).unwrap();
    assert_eq!(frame.len(), 1_048_580);
    host.write_frame(&frame).unwrap();
    let mut decoder = musebench_bridge::FrameDecoder::default();
    let deadline = Instant::now() + Duration::from_secs(8);
    let response = loop {
        assert!(Instant::now() < deadline);
        if let Some(bytes) = host.read_stdout(Duration::from_millis(500)).unwrap() {
            let values = decoder.push(&bytes).unwrap();
            if !values.is_empty() {
                break values[0].clone();
            }
        }
    };
    assert_eq!(response["requestId"], "max");
    assert_eq!(response["error"]["code"], "rejected");
    let receipt = host.stop().unwrap();
    assert_eq!(receipt.active_processes, 0);
}

#[test]
fn runtime_hash_mismatch_rejects_before_parent_capability_or_process_start() {
    let f = Fixture::new();
    let fake = f.0.join("node.exe");
    fs::write(&fake, b"not the pinned runtime").unwrap();
    let mut launch = f.launch(repo().join("src/compat/rust-host.mjs"), "wrong-node");
    launch.node_exe = fake;
    assert!(OwnedHost::launch(f.profile(), launch).is_err());
    assert!(!f.0.join("profiles/run/.rust-profile-owner.json").exists());
}

#[test]
fn replaced_profile_path_cannot_write_launch_capability_or_start_worker() {
    let f = Fixture::new();
    let outside = Fixture::new();
    let mut profile = PilotProfile::open(&f.0, &f.0.join("profiles/run")).unwrap();
    let redirected = f.0.join("profiles/redirected");
    std::os::windows::fs::symlink_dir(outside.0.join("profiles/run"), &redirected).unwrap();
    profile.data_dir = redirected.clone();
    let sentinel = f.0.join("worker-started");
    let script=f.worker(&format!("import {{writeFileSync}} from 'node:fs';writeFileSync({:?},'started');setInterval(()=>{{}},1000)",sentinel.to_string_lossy()));
    let host = OwnedHost::launch(Arc::new(profile), f.launch(script, "replaced-profile"));
    let escaped_record = outside
        .0
        .join("profiles/run/.rust-profile-owner.json")
        .exists();
    let rejected = host.is_err();
    drop(host);
    fs::remove_dir(&redirected).unwrap();
    assert!(
        !escaped_record,
        "must reject before capability write follows junction"
    );
    assert!(rejected, "redirected profile launch must reject");
    assert!(
        !outside
            .0
            .join("profiles/run/.rust-profile-owner.json")
            .exists(),
        "must reject before capability write follows junction"
    );
    assert!(!sentinel.exists(), "worker must not start");
}

#[test]
fn leased_fixture_ancestors_cannot_be_replaced_while_owner_is_alive() {
    let f = Fixture::new();
    let profile = f.profile();
    for path in [f.0.join("profiles/run"), f.0.join("profiles"), f.0.clone()] {
        let renamed = path.with_extension("replacement-test");
        let moved = fs::rename(&path, &renamed).is_ok();
        if moved {
            fs::rename(&renamed, &path).unwrap();
        }
        assert!(
            !moved,
            "held fixture directory must deny rename/replacement: {}",
            path.display()
        );
    }
    drop(profile);
    let renamed = f.0.join("profiles/run-after-drop");
    fs::rename(f.0.join("profiles/run"), &renamed).unwrap();
    fs::rename(renamed, f.0.join("profiles/run")).unwrap();
}

#[test]
fn another_plain_directory_cannot_replace_the_original_leased_store_identity() {
    let f = Fixture::new();
    let replacement = f.0.join("profiles/not-leased");
    fs::create_dir(&replacement).unwrap();
    let mut profile = PilotProfile::open(&f.0, &f.0.join("profiles/run")).unwrap();
    profile.data_dir = replacement.canonicalize().unwrap();
    let result = OwnedHost::launch(
        Arc::new(profile),
        f.launch(repo().join("src/compat/rust-host.mjs"), "wrong-store"),
    );
    assert!(result.is_err());
    assert!(!replacement.join(".rust-profile-owner.json").exists());
}

#[test]
fn fixture_marker_cannot_change_between_launch_validation_and_use() {
    let f = Fixture::new();
    let profile = f.profile();
    let marker = f.0.join(".musebench-rust-pilot-fixture.json");
    assert!(fs::OpenOptions::new().write(true).open(&marker).is_err());
    assert!(fs::remove_file(&marker).is_err());
    profile.revalidate_owned_paths().unwrap();
    drop(profile);
    fs::OpenOptions::new().write(true).open(marker).unwrap();
}

#[test]
fn code_fixture_plan_is_an_explicit_fixed_opt_in() {
    let f = Fixture::new();
    let profile = f.profile();
    let script = f.worker(
        "process.stdout.write(JSON.stringify(process.argv.slice(2)));setInterval(()=>{},1000)",
    );
    for opt_in in [false, true] {
        let launch = f.launch(
            script.clone(),
            if opt_in {
                "plan-opt-in"
            } else {
                "plan-default"
            },
        );
        let mut host = if opt_in {
            OwnedHost::launch_code_fixture(profile.clone(), launch)
        } else {
            OwnedHost::launch(profile.clone(), launch)
        }
        .unwrap();
        let bytes = host.read_stdout(Duration::from_secs(8)).unwrap().unwrap();
        let args: Vec<String> = serde_json::from_slice(&bytes).unwrap();
        if opt_in {
            assert_eq!(
                &args[args.len() - 2..],
                ["--fixture-plan", "code-history-streams-v1"]
            );
        } else {
            assert!(!args.iter().any(|a| a == "--fixture-plan"));
        }
        host.stop().unwrap();
    }
}

#[test]
fn streaming_and_benchmark_launches_forward_only_the_fixed_typed_arguments() {
    let f = Fixture::new();
    let profile = f.profile();
    let script = f.worker(
        "process.stdout.write(JSON.stringify(process.argv.slice(2)));setInterval(()=>{},1000)",
    );
    let plan = f.0.join("benchmark-plan.json");
    fs::write(&plan, r#"{"generation":"typed-benchmark"}"#).unwrap();
    for streaming in [true, false] {
        let launch = f.launch(
            script.clone(),
            if streaming {
                "typed-streaming"
            } else {
                "typed-benchmark"
            },
        );
        let mut host = if streaming {
            OwnedHost::launch_code_stream_fixture(profile.clone(), launch)
        } else {
            OwnedHost::launch_code_benchmark(profile.clone(), launch, &plan)
        }
        .unwrap();
        let bytes = host.read_stdout(Duration::from_secs(8)).unwrap().unwrap();
        let args: Vec<String> = serde_json::from_slice(&bytes).unwrap();
        let expected = if streaming {
            vec![
                "--fixture-plan".into(),
                "code-history-streams-v1".into(),
                "--fixture-workload".into(),
                "streaming".into(),
            ]
        } else {
            vec![
                "--fixture-plan".into(),
                "code-history-streams-v1".into(),
                "--benchmark-plan".into(),
                musebench_platform::process::normal_path(&plan),
            ]
        };
        assert_eq!(&args[args.len() - 4..], expected);
        if !streaming {
            assert!(!args.iter().any(|arg| arg == "--fixture-workload"));
        }
        host.stop().unwrap();
    }
    assert!(
        OwnedHost::launch_code_benchmark(profile, f.launch(script, "wrong-generation"), &plan)
            .is_err()
    );
    assert!(!f.0.join("profiles/run/.rust-profile-owner.json").exists());
}

#[test]
fn real_history_unicode_chunks_changed_revision_and_ack_deadline() {
    let f = Fixture::new();
    let url = |relative: &str| {
        format!(
            "file:///{}",
            repo()
                .join(relative)
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('\\', "/")
        )
    };
    let script=f.worker(&format!(r#"
import path from 'node:path';import {{DatabaseSync}} from 'node:sqlite';
import {{openFixtureController,createRustHost}} from {host:?};import {{createRustHostAdapter}} from {adapter:?};import {{createHistoryStore}} from {history:?};
const a=process.argv.slice(2),fixtureRoot=a[a.indexOf('--fixture-root')+1],dataDir=a[a.indexOf('--data-dir')+1],generation=a[a.indexOf('--generation')+1];
const h=await openFixtureController({{fixtureRoot,dataDir,generation,ownerCapability:process.env.MUSEBENCH_RUST_OWNER_CAPABILITY}});
for(const action of [{{type:'openProject',path:path.join(fixtureRoot,'project')}},{{type:'newTask',request:'History fixture',mode:'manual'}}]){{const s=await h.controller.dispatch(action);if(s.error)throw Error(s.error);}}
const db=new DatabaseSync(path.join(dataDir,'musebench.sqlite')),history=createHistoryStore(db),taskId=h.controller.getState().task.id;
history.put(taskId,{{id:'long',role:'assistant',at:'2026-11-05T00:00:00Z',text:'x'.repeat(65535)+'🧭'+'尾'.repeat(30000)}});
const adapter=createRustHostAdapter({{controller:h.controller,generation}});
createRustHost({{generation,input:process.stdin,output:process.stdout,adapter:{{...adapter,async draftSave(input){{const receipt=await adapter.draftSave(input);if(input.text==='replace body')history.put(taskId,{{id:'long',role:'assistant',at:'2026-11-05T00:00:00Z',text:'changed'}});return receipt;}},async close(){{const receipt=await adapter.close();db.close();await h.close();return receipt;}}}}}});
"#,host=url("src/compat/rust-host.mjs"),adapter=url("src/compat/rust-host-adapter.mjs"),history=url("src/controller/chat-history.mjs")));
    let host = OwnedHost::launch(f.profile(), f.launch(script, "history-a")).unwrap();
    let mut client = HostClient::connect(host, Duration::from_secs(8)).unwrap();
    let HostResponse::Snapshot(snapshot) =
        client.request(HostRequest::SnapshotRead(Empty {})).unwrap()
    else {
        panic!()
    };
    let draft = snapshot
        .drafts
        .iter()
        .find(|d| d.task_id.is_some())
        .unwrap();
    let HostResponse::History(page) = client
        .request(HostRequest::HistoryRead(HistoryRead {
            task_id: draft.task_id.clone().unwrap(),
            cursor: None,
            page_size: Some(100),
        }))
        .unwrap()
    else {
        panic!()
    };
    let preview = page.messages.iter().find(|m| m.id == "long").unwrap();
    assert_eq!(preview.text_preview.len(), 8192);
    assert!(preview.preview_incomplete);
    let mut full = String::new();
    let mut cursor = None;
    loop {
        let HostResponse::Text(chunk) = client
            .request(HostRequest::MessageTextRead(MessageTextRead {
                body_ref: preview.body_ref.clone(),
                cursor,
            }))
            .unwrap()
        else {
            panic!()
        };
        assert!(chunk.text.len() <= 65536);
        full.push_str(&chunk.text);
        cursor = chunk.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(
        full,
        format!("{}🧭{}", "x".repeat(65535), "尾".repeat(30000))
    );
    let HostResponse::Text(first) = client
        .request(HostRequest::MessageTextRead(MessageTextRead {
            body_ref: preview.body_ref.clone(),
            cursor: None,
        }))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(first.text.len(), 65535);
    let mut token = draft.draft_revision.clone();
    for text in ["one", "two", "replace body"] {
        let HostResponse::Draft(receipt) = client
            .request(HostRequest::DraftSave(DraftSave {
                project_id: draft.project_id.clone(),
                task_id: draft.task_id.clone(),
                text: text.into(),
                expected_draft_revision: token,
            }))
            .unwrap()
        else {
            panic!()
        };
        token = receipt.draft_revision;
    }
    let event = client.take_invalidation().unwrap();
    assert_eq!(event.revision.0, 1);
    assert!(client.take_invalidation().is_none());
    client
        .request(HostRequest::StateAck(StateAck {
            revision: event.revision,
        }))
        .unwrap();
    // The host emits pending invalidation before the ack receipt or immediately after it.
    let pending = client
        .take_invalidation()
        .or_else(|| {
            client.poll(Duration::from_millis(100)).unwrap();
            client.take_invalidation()
        })
        .unwrap();
    assert_eq!(pending.revision.0, 3);
    assert!(pending
        .changed_task_ids
        .contains(draft.task_id.as_ref().unwrap()));
    // Request an applied snapshot; a future ack is explicitly rejected.
    assert!(matches!(
        client.request(HostRequest::StateAck(StateAck {
            revision: Revision(999)
        })),
        Err(HostError::Rejected)
    ));
    std::thread::sleep(Duration::from_millis(2100));
    client.poll(Duration::from_secs(1)).unwrap();
    let resync = client.take_invalidation().unwrap();
    assert_eq!(resync.revision.0, 3);
    assert!(resync.resync);
    assert!(matches!(
        client.request(HostRequest::MessageTextRead(MessageTextRead {
            body_ref: preview.body_ref.clone(),
            cursor: first.next_cursor
        })),
        Err(HostError::Stale)
    ));
    client.request(HostRequest::SnapshotRead(Empty {})).unwrap();
    client
        .request(HostRequest::StateAck(StateAck {
            revision: Revision(3),
        }))
        .unwrap();
    let HostResponse::Ack(stale) = client
        .request(HostRequest::StateAck(StateAck {
            revision: Revision(1),
        }))
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(stale.acknowledged_revision.0, 3);
    client.shutdown().unwrap();
}
