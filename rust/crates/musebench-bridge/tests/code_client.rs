#![cfg(windows)]
use musebench_bridge::{code_client::*, FrameDecoder, HostError};
use musebench_core::code_protocol::*;
use musebench_platform::{
    process::{HostLaunch, OwnedHost},
    profile::PilotProfile,
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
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
            "musebench-code-v2-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::create_dir(root.join("project")).unwrap();
        fs::write(root.join("project/note.txt"), "Owned v2 fixture").unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        Self(root)
    }
    fn profile(&self) -> Arc<PilotProfile> {
        Arc::new(PilotProfile::open(&self.0, &self.0.join("profiles/run")).unwrap())
    }
    fn launch(&self, script: PathBuf, generation: &str) -> HostLaunch {
        HostLaunch {
            node_exe: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
            helper_exe: repo().join("native/bin/MuseBenchJob.exe"),
            working_dir: repo(),
            host_script: script,
            generation: generation.into(),
            timeout: None,
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct OwnedTransport {
    host: OwnedHost,
    decoder: FrameDecoder,
    events: VecDeque<CodeTransportEvent>,
    split: bool,
}
impl OwnedTransport {
    fn new(host: OwnedHost) -> Self {
        Self {
            host,
            decoder: FrameDecoder::default(),
            events: VecDeque::new(),
            split: true,
        }
    }
}
impl CodeTransport for OwnedTransport {
    fn generation(&self) -> &str {
        self.host.generation()
    }
    fn write_code(&mut self, request: &CodeRequest) -> Result<(), HostError> {
        let bytes = musebench_bridge::encode_frame(request)?;
        if self.split {
            for chunk in bytes.chunks(7) {
                self.host.write_frame(chunk).map_err(|e| {
                    eprintln!("owned transport: {e:?}");
                    HostError::Disconnected
                })?;
            }
        } else {
            self.host.write_frame(&bytes).map_err(|e| {
                eprintln!("owned transport: {e:?}");
                HostError::Disconnected
            })?;
        }
        Ok(())
    }
    fn read_code_event(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<CodeTransportEvent>, HostError> {
        if let Some(event) = self.events.pop_front() {
            return Ok(Some(event));
        }
        if let Some(bytes) = self
            .host
            .read_stdout(timeout)
            .map_err(|_| HostError::Disconnected)?
        {
            for mut frame in self.decoder.push(&bytes)? {
                if frame["protocol"] != 2 || frame["generation"] != self.host.generation() {
                    return Err(HostError::Rejected);
                }
                match frame["kind"].as_str() {
                    Some("response") => self.events.push_back(CodeTransportEvent::Response(
                        Box::new(serde_json::from_value(frame).map_err(|e| {
                            eprintln!("typed frame: {e}");
                            HostError::Rejected
                        })?),
                    )),
                    Some("state.invalidated") if frame["domain"] == "code" => {
                        let o = frame.as_object_mut().ok_or(HostError::Rejected)?;
                        for key in ["protocol", "generation", "kind", "domain"] {
                            o.remove(key);
                        }
                        self.events.push_back(CodeTransportEvent::Invalidation(
                            serde_json::from_value(frame).map_err(|e| {
                                eprintln!("typed frame: {e}");
                                HostError::Rejected
                            })?,
                        ));
                    }
                    _ => {
                        eprintln!(
                            "unexpected kind/domain: {} {}",
                            frame["kind"], frame["domain"]
                        );
                        return Err(HostError::Rejected);
                    }
                }
            }
        }
        Ok(self.events.pop_front())
    }
    fn abort_owned(&mut self) -> Result<(), HostError> {
        self.host
            .stop()
            .map(|_| ())
            .map_err(|_| HostError::UnknownOutcome)
    }
    fn cleanup_confirmed(&self) -> bool {
        self.host.cleanup_confirmed()
    }
}
fn operation(method: &str, params: Value) -> CodeOperation {
    serde_json::from_value(json!({"method":method,"params":params})).unwrap()
}
fn call(client: &mut CodeClient<OwnedTransport>, method: &str, params: Value) -> CodeResponse {
    let request = client.next_request(operation(method, params)).unwrap();
    client.request(request).unwrap()
}
fn snapshot(client: &mut CodeClient<OwnedTransport>) -> CodeSnapshot {
    match call(client, "code.snapshot", json!({})).result.unwrap() {
        CodeResult::CodeSnapshot(CodeData::Inline(s)) => s,
        _ => panic!("Expected typed snapshot"),
    }
}
fn start_chat(client: &mut CodeClient<OwnedTransport>) -> Target {
    let s = snapshot(client);
    call(
        client,
        "code.project.create",
        json!({"target":s.active,"expected":{"selection":s.selection},"name":"Owned protocol two","goals":"Fixture only","context":"No provider"}),
    );
    let s = snapshot(client);
    call(
        client,
        "code.task.create",
        json!({"target":s.active,"expected":{"selection":s.selection},"request":"Owned durable chat","mode":"manual"}),
    );
    snapshot(client).active.unwrap()
}
fn graceful(mut client: CodeClient<OwnedTransport>) {
    let response = call(
        &mut client,
        "shutdown",
        json!({"reason":"owned fixture complete"}),
    );
    assert!(matches!(
        response.result,
        Some(CodeResult::Shutdown(CodeData::Inline(_)))
    ));
    let mut transport = client.into_transport();
    transport.host.confirm_exit(Duration::from_secs(8)).unwrap();
    assert!(transport.cleanup_confirmed());
}

#[test]
fn actual_owned_v2_host_splits_frames_persists_draft_and_confirms_cleanup() {
    let f = Fixture::new();
    let profile = f.profile();
    let host = OwnedHost::launch_protocol2_fixture(
        profile.clone(),
        f.launch(repo().join("src/compat/rust-host.mjs"), "v2-owned-a"),
    )
    .unwrap();
    assert!(OwnedHost::launch_protocol2_fixture(
        profile.clone(),
        f.launch(repo().join("src/compat/rust-host.mjs"), "duplicate")
    )
    .is_err());
    let mut client =
        CodeClient::connect(OwnedTransport::new(host), Duration::from_secs(15)).unwrap();
    let target = start_chat(&mut client);
    let response = call(
        &mut client,
        "code.draft.save",
        json!({"owner":target,"expectedDraftRevision":"0","text":"Durable owned protocol two 🧭","mode":"plan","files":[],"images":[],"annotations":[]}),
    );
    assert!(matches!(
        response.result,
        Some(CodeResult::CodeDraftSave(MutationReceipt {
            outcome: CodeOutcome::Applied,
            ..
        }))
    ));
    graceful(client);
    assert!(!f.0.join("profiles/run/.rust-profile-owner.json").exists());
    assert!(!f.0.join("profiles/run/.rust-host-owner.json").exists());
    let host = OwnedHost::launch_protocol2_fixture(
        profile,
        f.launch(repo().join("src/compat/rust-host.mjs"), "v2-owned-b"),
    )
    .unwrap();
    let mut client =
        CodeClient::connect(OwnedTransport::new(host), Duration::from_secs(15)).unwrap();
    let response = call(
        &mut client,
        "code.prompts.read",
        serde_json::to_value(&target).unwrap(),
    );
    match response.result.unwrap() {
        CodeResult::CodePromptsRead(CodeData::Inline(shelf)) => assert!(
            matches!(shelf.draft.unwrap().text,CodeData::Inline(text) if text=="Durable owned protocol two 🧭")
        ),
        _ => panic!("Expected durable draft"),
    };
    graceful(client);
}

#[test]
fn committed_v2_mutation_without_receipt_is_unknown_and_never_replayed() {
    let f = Fixture::new();
    let profile = f.profile();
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
    let script = f.0.join("worker.mjs");
    fs::write(&script,format!(r#"
import {{writeFile}} from 'node:fs/promises';import path from 'node:path';
import {{openFixtureController,createRustHost}} from {host:?};import {{createRustCodeAdapter}} from {adapter:?};
const a=process.argv.slice(2),fixtureRoot=a[a.indexOf('--fixture-root')+1],dataDir=a[a.indexOf('--data-dir')+1],generation=a[a.indexOf('--generation')+1];
const handle=await openFixtureController({{fixtureRoot,dataDir,generation,ownerCapability:process.env.MUSEBENCH_RUST_OWNER_CAPABILITY}});
const code=createRustCodeAdapter({{controller:handle.controller,generation,capabilities:['code.fixture.v1']}});
createRustHost({{generation,input:process.stdin,output:process.stdout,codeAdapter:{{...code,async request(request){{const response=await code.request(request);if(request.method==='code.draft.save'&&response.result?.outcome==='applied'){{await writeFile(path.join(fixtureRoot,'committed.txt'),request.requestId);await new Promise(()=>{{}});}}return response;}},async close(){{const receipt=await code.close();await handle.close();return receipt;}}}}}});
"#,host=url("src/compat/rust-host.mjs"),adapter=url("src/compat/rust-code-adapter.mjs"))).unwrap();
    let host =
        OwnedHost::launch_protocol2_fixture(profile.clone(), f.launch(script, "v2-unknown-a"))
            .unwrap();
    let mut client =
        CodeClient::connect(OwnedTransport::new(host), Duration::from_secs(2)).unwrap();
    let target = start_chat(&mut client);
    let request=client.next_request(operation("code.draft.save",json!({"owner":target,"expectedDraftRevision":"0","text":"Committed before receipt loss","mode":"chat","files":[],"images":[],"annotations":[]}))).unwrap();
    let id = request.request_id.clone();
    assert_eq!(
        client.request(request).unwrap_err(),
        HostError::UnknownOutcome
    );
    assert!(client.cleanup_confirmed());
    assert_eq!(fs::read_to_string(f.0.join("committed.txt")).unwrap(), id);
    drop(client);
    let host = OwnedHost::launch_protocol2_fixture(
        profile,
        f.launch(repo().join("src/compat/rust-host.mjs"), "v2-unknown-b"),
    )
    .unwrap();
    let mut client =
        CodeClient::connect(OwnedTransport::new(host), Duration::from_secs(15)).unwrap();
    let response = call(
        &mut client,
        "code.prompts.read",
        serde_json::to_value(target).unwrap(),
    );
    match response.result.unwrap() {
        CodeResult::CodePromptsRead(CodeData::Inline(shelf)) => assert!(
            matches!(shelf.draft.unwrap().text,CodeData::Inline(text) if text=="Committed before receipt loss")
        ),
        _ => panic!("Expected persisted mutation"),
    };
    assert_eq!(fs::read_to_string(f.0.join("committed.txt")).unwrap(), id);
    graceful(client);
}
