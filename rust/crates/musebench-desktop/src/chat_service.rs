//! Bounded service-thread bridge. No GPUI entity or window crosses this boundary.
use musebench_bridge::{HostClient, HostError};
use musebench_core::{
    model::{BodyTicket, DraftSaveTicket, PageTicket},
    protocol::*,
};
use musebench_platform::{
    process::{HostLaunch, OwnedHost},
    profile::PilotProfile,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

#[derive(Clone)]
pub struct HostConfig {
    pub directory: PathBuf,
    pub node: PathBuf,
    pub generation: String,
    pub benchmark_plan: Option<PathBuf>,
}
pub enum Command {
    Connect,
    Reconnect,
    Snapshot,
    Page {
        task: String,
        nonce: u64,
        ticket: PageTicket,
    },
    Body(BodyTicket),
    Save(DraftSaveTicket),
    Ack(Revision),
    Observation {
        receipt: serde_json::Value,
        cache_rows: Vec<[String; 4]>,
        stream_rows: Vec<[String; 3]>,
    },
    Stop,
}
pub enum Event {
    Connected(String, Snapshot),
    Snapshot(Snapshot),
    Page(String, u64, PageTicket, Result<HistoryPage, HostError>),
    Body(BodyTicket, Result<TextChunk, HostError>),
    Saved(DraftSaveTicket, Result<DraftReceipt, HostError>),
    Invalidated(Invalidation),
    Benchmark(serde_json::Value),
    Error(HostError),
    Closed(Cleanup),
}
#[derive(Debug, Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cleanup {
    pub persistence_drained: bool,
    pub confirmed: bool,
    pub normal_exit: bool,
    pub error: Option<String>,
}
impl Cleanup {
    pub fn fully_confirmed(&self) -> bool {
        self.persistence_drained && self.confirmed && self.normal_exit
    }
}
#[derive(Debug, Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolCounts {
    pub snapshot_read: u64,
    pub history_read: u64,
    pub message_text_read: u64,
    pub draft_save: u64,
    pub state_ack: u64,
}
type Connector =
    Box<dyn FnMut(&Arc<PilotProfile>, &HostConfig) -> Result<HostClient, HostError> + Send>;
type Reconnect =
    Box<dyn FnMut(&mut Option<HostClient>) -> Result<String, (HostError, Cleanup)> + Send>;
struct ActorState {
    stop: Arc<AtomicBool>,
    admission: Arc<Mutex<bool>>,
    cleanup: Arc<Mutex<Cleanup>>,
    counts: Arc<Mutex<ProtocolCounts>>,
}
#[derive(Clone)]
pub struct ServiceHandle {
    commands: SyncSender<Command>,
    events: Arc<Mutex<Receiver<Event>>>,
    pub cleanup: Arc<Mutex<Cleanup>>,
    stop: Arc<AtomicBool>,
    admission: Arc<Mutex<bool>>,
    counts: Arc<Mutex<ProtocolCounts>>,
}
impl ServiceHandle {
    pub fn poll(&self) -> Vec<Event> {
        self.events
            .lock()
            .map(|rx| rx.try_iter().take(32).collect())
            .unwrap_or_default()
    }
    pub fn send(&self, command: Command) -> Result<(), HostError> {
        let mut admission = self.admission.lock().map_err(|_| HostError::Rejected)?;
        if !*admission {
            return Err(HostError::Rejected);
        }
        if matches!(command, Command::Stop) {
            *admission = false;
            self.stop.store(true, Ordering::Release);
            return Ok(());
        }
        self.commands
            .try_send(command)
            .map_err(|_| HostError::Rejected)
    }
    pub fn stop_admission(&self) {
        let mut admission = self.admission.lock().unwrap_or_else(|p| p.into_inner());
        *admission = false;
        self.stop.store(true, Ordering::Release);
    }
    pub fn is_accepting(&self) -> bool {
        self.admission.lock().map(|v| *v).unwrap_or(false)
    }
    pub fn protocol_counts(&self) -> ProtocolCounts {
        self.counts.lock().map(|v| v.clone()).unwrap_or_default()
    }
}
pub struct ServiceOwner {
    pub handle: ServiceHandle,
    thread: Option<thread::JoinHandle<()>>,
}
impl ServiceOwner {
    pub fn new(profile: Arc<PilotProfile>, config: HostConfig) -> Self {
        Self::with_connector(profile, config, Box::new(connect_host))
    }
    fn with_connector(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        connector: Connector,
    ) -> Self {
        Self::with_reconnect(profile, config, connector, Box::new(prepare_reconnect))
    }
    fn with_reconnect(
        profile: Arc<PilotProfile>,
        config: HostConfig,
        connector: Connector,
        reconnect: Reconnect,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel(32);
        let (events, event_rx) = mpsc::sync_channel(32);
        let handle = ServiceHandle {
            commands: tx,
            events: Arc::new(Mutex::new(event_rx)),
            cleanup: Arc::new(Mutex::new(Cleanup::default())),
            stop: Arc::new(AtomicBool::new(false)),
            admission: Arc::new(Mutex::new(true)),
            counts: Arc::new(Mutex::new(ProtocolCounts::default())),
        };
        let state = ActorState {
            cleanup: handle.cleanup.clone(),
            stop: handle.stop.clone(),
            admission: handle.admission.clone(),
            counts: handle.counts.clone(),
        };
        let thread =
            thread::spawn(move || run(profile, config, rx, events, state, connector, reconnect));
        Self {
            handle,
            thread: Some(thread),
        }
    }
    /// Called after GPUI exits, never on its UI thread. Drain bounded receipts
    /// while joining so a closed window cannot strand a worker in channel.send.
    pub fn shutdown(&mut self) -> Cleanup {
        self.handle.stop_admission();
        debug_assert!(!self.handle.is_accepting());
        if let Some(worker) = self.thread.take() {
            while !worker.is_finished() {
                let _ = self.handle.poll();
                thread::sleep(Duration::from_millis(10));
            }
            let _ = worker.join();
        }
        self.handle
            .cleanup
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default()
    }
}

fn prepare_reconnect(client: &mut Option<HostClient>) -> Result<String, (HostError, Cleanup)> {
    if let Some(mut host) = client.take() {
        if host.abort_owned().is_err() || !host.cleanup_confirmed() {
            return Err((
                HostError::UnknownOutcome,
                Cleanup {
                    persistence_drained: false,
                    confirmed: false,
                    normal_exit: false,
                    error: Some("Owned cleanup was not confirmed before reconnect".into()),
                },
            ));
        }
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| {
        (
            HostError::Rejected,
            Cleanup {
                persistence_drained: false,
                confirmed: true,
                normal_exit: false,
                error: Some("Reconnect generation could not be created".into()),
            },
        )
    })?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn rejected_command(command: Command) -> Option<Event> {
    match command {
        Command::Page {
            task,
            nonce,
            ticket,
        } => Some(Event::Page(task, nonce, ticket, Err(HostError::Rejected))),
        Command::Body(ticket) => Some(Event::Body(ticket, Err(HostError::Rejected))),
        Command::Save(ticket) => Some(Event::Saved(ticket, Err(HostError::Rejected))),
        Command::Snapshot | Command::Ack(_) | Command::Connect | Command::Reconnect => {
            Some(Event::Error(HostError::Rejected))
        }
        _ => None,
    }
}

fn connect_host(profile: &Arc<PilotProfile>, config: &HostConfig) -> Result<HostClient, HostError> {
    let launch = HostLaunch {
        node_exe: config.node.clone(),
        helper_exe: config.directory.join("native/bin/MuseBenchJob.exe"),
        working_dir: config.directory.clone(),
        host_script: config.directory.join("src/compat/rust-host.mjs"),
        generation: config.generation.clone(),
        timeout: None,
    };
    let owned = if let Some(plan) = &config.benchmark_plan {
        OwnedHost::launch_code_benchmark(profile.clone(), launch, plan)
    } else {
        OwnedHost::launch_code_stream_fixture(profile.clone(), launch)
    };
    HostClient::connect(
        owned.map_err(|_| HostError::Rejected)?,
        Duration::from_secs(8),
    )
}
fn request(
    host: &mut HostClient,
    counts: &Arc<Mutex<ProtocolCounts>>,
    command: HostRequest,
) -> Result<HostResponse, HostError> {
    if let Ok(mut c) = counts.lock() {
        let counter = match &command {
            HostRequest::SnapshotRead(_) => Some(&mut c.snapshot_read),
            HostRequest::HistoryRead(_) => Some(&mut c.history_read),
            HostRequest::MessageTextRead(_) => Some(&mut c.message_text_read),
            HostRequest::DraftSave(_) => Some(&mut c.draft_save),
            HostRequest::StateAck(_) => Some(&mut c.state_ack),
            _ => None,
        };
        if let Some(n) = counter {
            *n = n.saturating_add(1);
        }
    }
    host.request(command)
}
fn hash_prepend_observation(
    receipt: &mut serde_json::Value,
    rows: &[[String; 4]],
    retained: &mut Option<serde_json::Value>,
) {
    use sha2::{Digest, Sha256};
    let hash = |value: &serde_json::Value| {
        format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(value).expect("JSON values serialize"))
        )
    };
    let history = receipt["view"]["taskId"] == "fixture-history";
    let mut action = receipt["historyPrepend"].clone();
    for side in ["before", "after"] {
        let Some(value) = action.get_mut(side).and_then(|v| v.as_object_mut()) else {
            continue;
        };
        for key in ["loadedIdsSha256", "loadedContentSha256", "contentSha256"] {
            value.remove(key);
        }
        if !history {
            continue;
        }
        let Some(ids) = value.get("loadedIds").and_then(|v| v.as_array()) else {
            continue;
        };
        let Some(ids) = ids
            .iter()
            .map(|v| v.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let unique: std::collections::BTreeSet<_> = ids.iter().collect();
        if ids.is_empty() || ids.len() > 600 || unique.len() != ids.len() {
            continue;
        }
        let subset: Vec<_> = rows.iter().filter(|row| unique.contains(&row[0])).collect();
        if subset
            .iter()
            .map(|row| row[0].as_str())
            .ne(ids.iter().map(String::as_str))
        {
            continue;
        }
        value.insert(
            "loadedIdsSha256".into(),
            serde_json::json!(hash(&serde_json::json!(ids))),
        );
        let content = serde_json::json!(hash(&serde_json::json!(subset)));
        value.insert("loadedContentSha256".into(), content.clone());
        value.insert("contentSha256".into(), content);
    }
    if history
        && action["status"] == "complete"
        && action["taskId"] == "fixture-history"
        && action["before"]["contentSha256"].is_string()
        && action["after"]["contentSha256"].is_string()
    {
        *retained = Some(action.clone());
    }
    if !history {
        if let Some(prior) = retained {
            action = prior.clone();
        }
    }
    if !action.is_null() {
        receipt["historyPrepend"] = action;
    }
}
impl Drop for ServiceOwner {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run(
    profile: Arc<PilotProfile>,
    mut config: HostConfig,
    commands: Receiver<Command>,
    events: SyncSender<Event>,
    state: ActorState,
    mut connector: Connector,
    mut reconnect: Reconnect,
) {
    let ActorState {
        stop,
        admission,
        cleanup,
        counts,
    } = state;
    let mut client: Option<HostClient> = None;
    let mut terminal_cleanup = None;
    let mut host_attempted = false;
    let mut benchmark_receipt: Option<serde_json::Value> = None;
    let mut last_prepend = None;
    let mut controller_sequence = String::new();
    let mut last_controller_read = std::time::Instant::now();
    loop {
        // Admission and its stop flag share a mutex at the send boundary. Once
        // fenced, no accepted command can arrive after this queue becomes empty.
        let next = if stop.load(Ordering::Acquire) {
            match commands.try_recv() {
                Ok(command) => Ok(command),
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            }
        } else {
            commands.recv_timeout(Duration::from_millis(15))
        };
        match next {
            Ok(command) if terminal_cleanup.is_some() => {
                // The admission fence makes this a finite drain. These commands
                // never reached a host: retain their original correlated owner.
                if let Some(event) = rejected_command(command) {
                    if events.send(event).is_err() {
                        break;
                    }
                }
                continue;
            }
            Ok(Command::Stop) => {
                stop.store(true, Ordering::Release);
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Command::Observation {
                mut receipt,
                cache_rows,
                stream_rows,
            }) => {
                receipt["protocolCounts"] = counts
                    .lock()
                    .map(|c| serde_json::json!(&*c))
                    .unwrap_or(serde_json::Value::Null);
                hash_prepend_observation(&mut receipt, &cache_rows, &mut last_prepend);
                use sha2::{Digest, Sha256};
                let hash = |value: &serde_json::Value| {
                    format!(
                        "{:x}",
                        Sha256::digest(serde_json::to_vec(value).unwrap_or_default())
                    )
                };
                let ids: Vec<_> = cache_rows.iter().map(|row| row[0].clone()).collect();
                receipt["view"]["loadedIdsSha256"] =
                    serde_json::json!(hash(&serde_json::json!(ids)));
                receipt["view"]["loadedContentSha256"] =
                    serde_json::json!(hash(&serde_json::json!(cache_rows)));
                receipt["view"]["contentSha256"] = receipt["view"]["loadedContentSha256"].clone();
                receipt["view"]["streams"] = serde_json::json!(stream_rows.into_iter().map(|row| serde_json::json!({"taskId":row[0],"bodyId":row[1],"textSha256":format!("{:x}",Sha256::digest(row[2].as_bytes())),"utf8Bytes":row[2].len()})).collect::<Vec<_>>());
                if let Ok(bytes) = serde_json::to_vec(&receipt) {
                    if profile
                        .write_observation(
                            musebench_platform::profile::ObservationFile::BenchmarkReceipt,
                            &bytes,
                        )
                        .is_ok()
                    {
                        benchmark_receipt = Some(receipt);
                    }
                }
            }
            Ok(command @ (Command::Connect | Command::Reconnect)) => {
                if matches!(command, Command::Reconnect) {
                    last_prepend = None;
                    if config.benchmark_plan.is_some() {
                        let _ = events.send(Event::Error(HostError::Rejected));
                        continue;
                    }
                    match reconnect(&mut client) {
                        Ok(generation) => config.generation = generation,
                        Err((error, receipt)) => {
                            let mut accepting = admission.lock().unwrap_or_else(|p| p.into_inner());
                            *accepting = false;
                            stop.store(true, Ordering::Release);
                            drop(accepting);
                            terminal_cleanup = Some(receipt);
                            let _ = events.send(Event::Error(error));
                            continue;
                        }
                    }
                }
                if client.is_some() {
                    continue;
                }
                host_attempted = true;
                match connector(&profile, &config) {
                    Ok(mut host) => {
                        match request(&mut host, &counts, HostRequest::SnapshotRead(Empty {})) {
                            Ok(HostResponse::Snapshot(snapshot)) => {
                                let _ = events
                                    .send(Event::Connected(config.generation.clone(), snapshot));
                                client = Some(host);
                            }
                            _ => {
                                let _ = host.shutdown();
                                let _ = events.send(Event::Error(HostError::Disconnected));
                            }
                        }
                    }
                    Err(error) => {
                        let _ = events.send(Event::Error(error));
                    }
                }
            }
            Ok(command) => {
                if let Some(host) = &mut client {
                    let event = match command {
                        Command::Snapshot => {
                            match request(host, &counts, HostRequest::SnapshotRead(Empty {})) {
                                Ok(HostResponse::Snapshot(s)) => Some(Event::Snapshot(s)),
                                Err(e) => Some(Event::Error(e)),
                                _ => Some(Event::Error(HostError::Rejected)),
                            }
                        }
                        Command::Page {
                            task,
                            nonce,
                            ticket,
                        } => {
                            let result = request(
                                host,
                                &counts,
                                HostRequest::HistoryRead(HistoryRead {
                                    task_id: task.clone(),
                                    cursor: ticket.cursor().map(str::to_owned),
                                    page_size: Some(100),
                                }),
                            )
                            .and_then(|r| match r {
                                HostResponse::History(page) => Ok(page),
                                _ => Err(HostError::Rejected),
                            });
                            Some(Event::Page(task, nonce, ticket, result))
                        }
                        Command::Body(ticket) => {
                            let result = request(
                                host,
                                &counts,
                                HostRequest::MessageTextRead(MessageTextRead {
                                    body_ref: ticket.body_ref.clone(),
                                    cursor: ticket.cursor.clone(),
                                }),
                            )
                            .and_then(|r| match r {
                                HostResponse::Text(t) => Ok(t),
                                _ => Err(HostError::Rejected),
                            });
                            Some(Event::Body(ticket, result))
                        }
                        Command::Save(ticket) => {
                            let result = if ticket.generation() != config.generation {
                                Err(HostError::Rejected)
                            } else {
                                request(host, &counts, HostRequest::DraftSave(ticket.request()))
                                    .and_then(|r| match r {
                                        HostResponse::Draft(d) => Ok(d),
                                        _ => Err(HostError::Rejected),
                                    })
                            };
                            Some(Event::Saved(ticket, result))
                        }
                        Command::Ack(revision) => {
                            match request(
                                host,
                                &counts,
                                HostRequest::StateAck(StateAck { revision }),
                            ) {
                                Err(e) => Some(Event::Error(e)),
                                _ => None,
                            }
                        }
                        _ => None,
                    };
                    if let Some(event) = event {
                        if events.send(event).is_err() {
                            break;
                        }
                    }
                } else {
                    let event = rejected_command(command);
                    if let Some(event) = event {
                        if events.send(event).is_err() {
                            break;
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
        if !stop.load(Ordering::Acquire) {
            if let Some(host) = &mut client {
                if let Err(error) = host.poll(Duration::from_millis(1)) {
                    let _ = events.send(Event::Error(error));
                }
                while let Some(event) = host.take_invalidation() {
                    if events.send(Event::Invalidated(event)).is_err() {
                        break;
                    }
                }
            }
        }
        if config.benchmark_plan.is_some()
            && last_controller_read.elapsed() >= Duration::from_millis(100)
        {
            last_controller_read = std::time::Instant::now();
            if let Ok(bytes) = profile.read_benchmark_controller() {
                if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                    if let Some(sequence) = value["sequence"].as_str() {
                        if sequence != controller_sequence {
                            controller_sequence = sequence.into();
                            let _ = events.send(Event::Benchmark(value));
                        }
                    }
                }
            }
        }
    }
    let receipt = if let Some(receipt) = terminal_cleanup {
        receipt
    } else if let Some(mut host) = client {
        match host.shutdown() {
            Ok(receipt) => Cleanup {
                persistence_drained: receipt.persistence_drained,
                confirmed: host.cleanup_confirmed(),
                normal_exit: receipt.termination == "normal-root-exit",
                error: None,
            },
            Err(error) => Cleanup {
                persistence_drained: false,
                confirmed: host.cleanup_confirmed(),
                normal_exit: false,
                error: Some(error.code().into()),
            },
        }
    } else {
        Cleanup {
            persistence_drained: false,
            confirmed: !host_attempted,
            normal_exit: false,
            error: host_attempted
                .then(|| "No confirmed cleanup receipt is available for the attempted host".into()),
        }
    };
    if let Ok(mut stored) = cleanup.lock() {
        *stored = receipt.clone();
    }
    if let Some(mut observation) = benchmark_receipt {
        crate::benchmark::finish_native_receipt(&mut observation, &receipt);
        observation["protocolCounts"] = counts
            .lock()
            .map(|c| serde_json::json!(&*c))
            .unwrap_or(serde_json::Value::Null);
        if let Some(sequence) = observation["sequence"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .and_then(|n| n.checked_add(1))
        {
            observation["sequence"] = serde_json::json!(sequence.to_string());
        }
        if let Ok(bytes) = serde_json::to_vec(&observation) {
            let _ = profile.write_observation(
                musebench_platform::profile::ObservationFile::BenchmarkReceipt,
                &bytes,
            );
        }
    }
    let _ = events.send(Event::Closed(receipt));
}

#[cfg(test)]
mod tests {
    use super::*;
    use musebench_core::model::{ChatCache, ComposerModel, PageKind};
    use std::{fs, path::Path, time::Instant};

    #[test]
    fn cleanup_requires_explicit_normal_exit_and_serializes_fail_closed() {
        let mut cleanup = Cleanup::default();
        assert_eq!(serde_json::to_value(&cleanup).unwrap()["normalExit"], false);
        cleanup.persistence_drained = true;
        cleanup.confirmed = true;
        assert!(!cleanup.fully_confirmed());
        cleanup.normal_exit = true;
        assert!(cleanup.fully_confirmed());
        assert_eq!(serde_json::to_value(&cleanup).unwrap()["normalExit"], true);
        cleanup.confirmed = false;
        assert!(!cleanup.fully_confirmed());
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "musebench-service-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(root.join("profiles/run")).unwrap();
            fs::create_dir(root.join("project")).unwrap();
            fs::write(root.join("project/note.txt"), "Owned service fixture").unwrap();
            fs::write(root.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
            Self(root)
        }
        fn profile(&self) -> Arc<PilotProfile> {
            Arc::new(PilotProfile::open(&self.0, &self.0.join("profiles/run")).unwrap())
        }
        fn config(&self) -> HostConfig {
            HostConfig {
                directory: repo(),
                node: repo().join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "service-generation".into(),
                benchmark_plan: None,
            }
        }
        fn script(&self, missing_shutdown: bool) -> PathBuf {
            let url = |file: &str| {
                format!(
                    "file:///{}",
                    repo()
                        .join(file)
                        .to_string_lossy()
                        .trim_start_matches(r"\\?\")
                        .replace('\\', "/")
                )
            };
            let source = format!(
                r#"
import path from 'node:path';import {{writeFile,access}} from 'node:fs/promises';
import {{openFixtureController,createRustHost}} from {host:?};
import {{createRustHostAdapter}} from {adapter:?};
const args=process.argv.slice(2),fixtureRoot=args[args.indexOf('--fixture-root')+1],dataDir=args[args.indexOf('--data-dir')+1],generation=args[args.indexOf('--generation')+1];
const h=await openFixtureController({{fixtureRoot,dataDir,generation,ownerCapability:process.env.MUSEBENCH_RUST_OWNER_CAPABILITY}});
if(!h.controller.getState().projects.length)for(const action of [{{type:'openProject',path:path.join(fixtureRoot,'project')}},{{type:'newTask',request:'Service close fixture',mode:'manual'}}]){{const state=await h.controller.dispatch(action);if(state.error)throw Error(state.error);}}
const a=createRustHostAdapter({{controller:h.controller,generation}});let reads=0;
createRustHost({{generation,input:process.stdin,output:process.stdout,adapter:{{...a,async snapshotRead(){{if(++reads===2){{await writeFile(path.join(fixtureRoot,'blocked-read'),'ready');while(!await access(path.join(fixtureRoot,'release-read')).then(()=>true,()=>false))await new Promise(r=>setTimeout(r,5));}}return a.snapshotRead();}},async close(){{const receipt=await a.close();await h.close();if({missing_shutdown})process.exit(0);return receipt;}}}}}});
"#,
                host = url("src/compat/rust-host.mjs"),
                adapter = url("src/compat/rust-host-adapter.mjs")
            );
            let file = self.0.join("service-worker.mjs");
            fs::write(&file, source).unwrap();
            file
        }
        fn connector(&self, missing_shutdown: bool) -> Connector {
            let script = self.script(missing_shutdown);
            Box::new(move |profile, config| {
                let launch = HostLaunch {
                    node_exe: config.node.clone(),
                    helper_exe: config.directory.join("native/bin/MuseBenchJob.exe"),
                    working_dir: config.directory.clone(),
                    host_script: script.clone(),
                    generation: config.generation.clone(),
                    timeout: None,
                };
                let host =
                    OwnedHost::launch(profile.clone(), launch).map_err(|_| HostError::Rejected)?;
                HostClient::connect(host, Duration::from_secs(3))
            })
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            assert!(self.0.starts_with(std::env::temp_dir()));
            assert!(self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("musebench-service-"));
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap()
    }
    fn wait_event(handle: &ServiceHandle, predicate: impl Fn(&Event) -> bool) -> Event {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            for event in handle.poll() {
                if predicate(&event) {
                    return event;
                }
            }
            assert!(Instant::now() < deadline, "service event deadline");
            thread::sleep(Duration::from_millis(5));
        }
    }
    fn connected(owner: &ServiceOwner) -> Snapshot {
        owner.handle.send(Command::Connect).unwrap();
        let Event::Connected(_, snapshot) =
            wait_event(&owner.handle, |e| matches!(e, Event::Connected(..)))
        else {
            unreachable!()
        };
        snapshot
    }
    fn save_ticket(draft: DraftSummary, generation: &str, text: &str) -> DraftSaveTicket {
        let mut composer = ComposerModel::new(generation, draft);
        composer.edit(text).unwrap();
        composer.begin_save().unwrap()
    }

    #[test]
    fn accepted_save_behind_controlled_actual_controller_read_drains_and_recovers() {
        let f = Fixture::new();
        let profile = f.profile();
        let config = f.config();
        let mut owner =
            ServiceOwner::with_connector(profile.clone(), config.clone(), f.connector(false));
        let snapshot = connected(&owner);
        let draft = snapshot
            .drafts
            .iter()
            .find(|d| d.task_id.is_some())
            .unwrap()
            .clone();
        let ticket = save_ticket(
            draft.clone(),
            &config.generation,
            "Accepted queued text survives normal close 🧭",
        );
        owner.handle.send(Command::Snapshot).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !f.0.join("blocked-read").exists() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        owner.handle.send(Command::Save(ticket)).unwrap();
        owner.handle.stop_admission();
        assert!(!owner.handle.is_accepting());
        assert_eq!(
            owner.handle.send(Command::Snapshot).unwrap_err(),
            HostError::Rejected
        );
        let counters = owner.handle.clone();
        let join = thread::spawn(move || owner.shutdown());
        fs::write(f.0.join("release-read"), "release owned read").unwrap();
        let cleanup = join.join().unwrap();
        assert!(cleanup.fully_confirmed());
        assert_eq!(counters.protocol_counts().draft_save, 1);
        let mut reopened = ServiceOwner::with_connector(profile, config, f.connector(false));
        let recovered = connected(&reopened);
        assert_eq!(
            recovered
                .drafts
                .iter()
                .find(|d| d.project_id == draft.project_id && d.task_id == draft.task_id)
                .unwrap()
                .text,
            "Accepted queued text survives normal close 🧭"
        );
        assert!(reopened.shutdown().persistence_drained);
    }

    #[test]
    fn failed_reconnect_returns_correlated_rejections_for_save_page_and_body() {
        let f = Fixture::new();
        let actual = f.connector(false);
        let mut actual = actual;
        let mut launches = 0;
        let connector: Connector = Box::new(move |p, c| {
            launches += 1;
            if launches == 1 {
                actual(p, c)
            } else {
                Err(HostError::Rejected)
            }
        });
        let mut owner = ServiceOwner::with_connector(f.profile(), f.config(), connector);
        let snapshot = connected(&owner);
        let draft = snapshot
            .drafts
            .iter()
            .find(|d| d.task_id.is_some())
            .unwrap()
            .clone();
        let save = save_ticket(draft, "service-generation", "Never dispatched");
        owner.handle.send(Command::Reconnect).unwrap();
        wait_event(&owner.handle, |e| {
            matches!(e, Event::Error(HostError::Rejected))
        });
        owner.handle.send(Command::Save(save.clone())).unwrap();
        let Event::Saved(ticket, Err(HostError::Rejected)) =
            wait_event(&owner.handle, |e| matches!(e, Event::Saved(..)))
        else {
            panic!("missing exact save rejection")
        };
        assert_eq!(ticket.generation(), save.generation());
        assert_eq!(ticket.request().text, save.request().text);
        let mut cache = ChatCache::new("service-generation");
        cache.activate("task-a");
        let page = cache.begin_page(PageKind::Latest).unwrap();
        owner
            .handle
            .send(Command::Page {
                task: "task-a".into(),
                nonce: 17,
                ticket: page.clone(),
            })
            .unwrap();
        let Event::Page(task, nonce, _, Err(HostError::Rejected)) =
            wait_event(&owner.handle, |e| matches!(e, Event::Page(..)))
        else {
            panic!("missing page rejection")
        };
        assert_eq!((task.as_str(), nonce), ("task-a", 17));
        cache
            .apply_page(
                "task-a",
                &page,
                HistoryPage {
                    messages: vec![MessagePreview {
                        id: "message-a".into(),
                        role: "assistant".into(),
                        at: "2026-11-06".into(),
                        turn_id: None,
                        text_preview: "preview".into(),
                        preview_incomplete: true,
                        capture_truncated: false,
                        body_ref: "fixture-body".into(),
                        attachments: vec![],
                    }],
                    next_cursor: None,
                    coverage: "app-received".into(),
                    total: 1,
                },
            )
            .unwrap();
        let key = cache.active().unwrap().messages[0].key.clone();
        let body = cache.begin_body(&key, None).unwrap();
        owner.handle.send(Command::Body(body)).unwrap();
        let Event::Body(ticket, Err(HostError::Rejected)) =
            wait_event(&owner.handle, |e| matches!(e, Event::Body(..)))
        else {
            panic!("missing body rejection")
        };
        assert_eq!(ticket.key, key);
        assert_eq!(owner.handle.protocol_counts().draft_save, 0);
        let _ = owner.shutdown();
    }

    #[test]
    fn confirmed_tree_exit_without_shutdown_receipt_never_confirms_benchmark_persistence() {
        let f = Fixture::new();
        let profile = f.profile();
        let mut config = f.config();
        config.benchmark_plan = Some(f.0.join("test-only-connector-plan"));
        let mut owner = ServiceOwner::with_connector(profile, config, f.connector(true));
        connected(&owner);
        owner
            .handle
            .send(Command::Observation {
                receipt: serde_json::json!({"sequence":"1","status":"complete","view":{}}),
                cache_rows: vec![],
                stream_rows: vec![],
            })
            .unwrap();
        let file = f.0.join("profiles/run/benchmark-receipt.json");
        let deadline = Instant::now() + Duration::from_secs(3);
        while !file.exists() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        let cleanup = owner.shutdown();
        assert!(cleanup.confirmed);
        assert!(!cleanup.persistence_drained);
        let receipt: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(receipt["cleanup"], "unknown");
        assert_eq!(receipt["status"], "failed");
        assert_eq!(receipt["controllerCleanup"]["confirmed"], true);
        assert_eq!(receipt["controllerCleanup"]["persistenceDrained"], false);
    }

    #[test]
    fn startup_readiness_is_completed_only_after_normal_owned_teardown() {
        let f = Fixture::new();
        let profile = f.profile();
        let mut config = f.config();
        config.benchmark_plan = Some(f.0.join("test-only-connector-plan"));
        let mut owner = ServiceOwner::with_connector(profile, config, f.connector(false));
        connected(&owner);
        owner.handle.send(Command::Observation {
            receipt: serde_json::json!({"sequence":"4","status":"startup-ready","cleanup":"pending","controller":{"status":"complete"},"view":{"closeRequested":false,"closeBlockers":[]}}),
            cache_rows: vec![], stream_rows: vec![],
        }).unwrap();
        let file = f.0.join("profiles/run/benchmark-receipt.json");
        let deadline = Instant::now() + Duration::from_secs(3);
        while !file.exists() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        let ready: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(ready["status"], "startup-ready");
        assert_eq!(ready["cleanup"], "pending");
        assert!(owner.shutdown().fully_confirmed());
        let final_receipt: serde_json::Value =
            serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(final_receipt["status"], "complete");
        assert_eq!(final_receipt["cleanup"], "confirmed");
        assert_eq!(final_receipt["sequence"], "5");
    }

    #[test]
    fn old_generation_save_after_reconnect_is_rejected_before_host_dispatch() {
        let f = Fixture::new();
        fs::write(f.0.join("release-read"), "test permits ordinary reads").unwrap();
        let mut owner = ServiceOwner::with_connector(f.profile(), f.config(), f.connector(false));
        let snapshot = connected(&owner);
        let draft = snapshot
            .drafts
            .iter()
            .find(|d| d.task_id.is_some())
            .unwrap()
            .clone();
        let ticket = save_ticket(draft, "service-generation", "Old generation cannot write");
        owner.handle.send(Command::Reconnect).unwrap();
        let Event::Connected(generation, _) =
            wait_event(&owner.handle, |e| matches!(e, Event::Connected(..)))
        else {
            unreachable!()
        };
        assert_ne!(generation, ticket.generation());
        owner.handle.send(Command::Save(ticket)).unwrap();
        let Event::Saved(_, Err(HostError::Rejected)) =
            wait_event(&owner.handle, |e| matches!(e, Event::Saved(..)))
        else {
            panic!("old generation was dispatched")
        };
        assert_eq!(owner.handle.protocol_counts().draft_save, 0);
        assert!(owner.shutdown().fully_confirmed());
    }

    fn terminal_reconnect_completes_queued_requests(termination_unknown: bool) {
        let f = Fixture::new();
        let (entered, entered_rx) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let parent_record = f.0.join("profiles/run/.rust-profile-owner.json");
        let mut owner = ServiceOwner::with_reconnect(
            f.profile(),
            f.config(),
            f.connector(false),
            Box::new(move |client| {
                entered.send(()).unwrap();
                release_rx.recv().unwrap();
                let mut host = client.take().unwrap();
                if termination_unknown {
                    // The actual helper stops, but its guarded ownership proof
                    // fails. Restore only our saved record to finish test-owned
                    // cleanup; the actor must retain the earlier unknown fact.
                    let original = fs::read(&parent_record).unwrap();
                    fs::write(&parent_record, br#"{"schemaVersion":0}"#).unwrap();
                    let failed = host.abort_owned();
                    fs::write(&parent_record, original).unwrap();
                    assert_eq!(failed.unwrap_err(), HostError::UnknownOutcome);
                    assert!(!host.cleanup_confirmed());
                }
                host.abort_owned().unwrap();
                assert!(host.cleanup_confirmed());
                Err((
                    if termination_unknown {
                        HostError::UnknownOutcome
                    } else {
                        HostError::Rejected
                    },
                    Cleanup {
                        persistence_drained: false,
                        confirmed: !termination_unknown,
                        normal_exit: false,
                        error: Some("Injected terminal reconnect failure".into()),
                    },
                ))
            }),
        );
        let snapshot = connected(&owner);
        let draft = snapshot
            .drafts
            .iter()
            .find(|d| d.task_id.is_some())
            .unwrap()
            .clone();
        let save = save_ticket(
            draft,
            "service-generation",
            "Terminal queued save stays undispatched",
        );
        let mut cache = ChatCache::new("service-generation");
        cache.activate("terminal-task");
        let page = cache.begin_page(PageKind::Latest).unwrap();
        cache
            .apply_page(
                "terminal-task",
                &page,
                HistoryPage {
                    messages: vec![MessagePreview {
                        id: "terminal-message".into(),
                        role: "assistant".into(),
                        at: "2026-11-06".into(),
                        turn_id: None,
                        text_preview: "preview".into(),
                        preview_incomplete: true,
                        capture_truncated: false,
                        body_ref: "terminal-body".into(),
                        attachments: vec![],
                    }],
                    next_cursor: None,
                    coverage: "app-received".into(),
                    total: 1,
                },
            )
            .unwrap();
        let body = cache
            .begin_body(&cache.active().unwrap().messages[0].key.clone(), None)
            .unwrap();
        owner.handle.send(Command::Reconnect).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        owner.handle.send(Command::Save(save.clone())).unwrap();
        owner
            .handle
            .send(Command::Page {
                task: "terminal-task".into(),
                nonce: 77,
                ticket: page,
            })
            .unwrap();
        owner.handle.send(Command::Body(body.clone())).unwrap();
        owner.handle.send(Command::Connect).unwrap();
        release.send(()).unwrap();
        let (mut saved, mut paged, mut bodied, mut closed) = (false, false, false, false);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !closed {
            for event in owner.handle.poll() {
                match event {
                    Event::Saved(ticket, Err(HostError::Rejected)) => {
                        assert_eq!(ticket.generation(), save.generation());
                        assert_eq!(ticket.request().text, save.request().text);
                        saved = true;
                    }
                    Event::Page(task, nonce, _, Err(HostError::Rejected)) => {
                        assert_eq!((task.as_str(), nonce), ("terminal-task", 77));
                        paged = true;
                    }
                    Event::Body(ticket, Err(HostError::Rejected)) => {
                        assert_eq!(ticket.key, body.key);
                        bodied = true;
                    }
                    Event::Closed(cleanup) => {
                        assert_eq!(cleanup.confirmed, !termination_unknown);
                        assert!(!cleanup.persistence_drained);
                        closed = true;
                    }
                    Event::Connected(..) => panic!("replacement host after terminal reconnect"),
                    _ => (),
                }
            }
            assert!(Instant::now() < deadline, "terminal completion deadline");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(
            saved && paged && bodied,
            "every accepted request needs its correlated rejection"
        );
        assert!(!owner.handle.is_accepting());
        assert_eq!(
            owner.handle.send(Command::Snapshot).unwrap_err(),
            HostError::Rejected
        );
        let counts = owner.handle.protocol_counts();
        assert_eq!(
            (
                counts.snapshot_read,
                counts.history_read,
                counts.message_text_read,
                counts.draft_save
            ),
            (1, 0, 0, 0)
        );
        owner.shutdown();
    }

    #[test]
    fn terminal_unknown_owned_cleanup_rejects_all_accepted_requests() {
        terminal_reconnect_completes_queued_requests(true);
    }

    #[test]
    fn terminal_generation_failure_rejects_all_accepted_requests() {
        terminal_reconnect_completes_queued_requests(false);
    }

    #[test]
    fn stop_admission_is_independent_of_full_command_queue() {
        let (commands, rx) = mpsc::sync_channel(32);
        let (_events, event_rx) = mpsc::sync_channel(32);
        let handle = ServiceHandle {
            commands,
            events: Arc::new(Mutex::new(event_rx)),
            cleanup: Arc::new(Mutex::new(Cleanup::default())),
            stop: Arc::new(AtomicBool::new(false)),
            admission: Arc::new(Mutex::new(true)),
            counts: Arc::new(Mutex::new(ProtocolCounts::default())),
        };
        for _ in 0..32 {
            handle.send(Command::Snapshot).unwrap();
        }
        handle.send(Command::Stop).unwrap();
        assert!(!handle.is_accepting());
        assert!(handle.stop.load(Ordering::Acquire));
        assert_eq!(rx.try_iter().count(), 32);
        assert_eq!(
            handle.send(Command::Snapshot).unwrap_err(),
            HostError::Rejected
        );
    }

    #[test]
    fn prepend_observation_hashes_actual_history_rows_and_retains_completed_action() {
        let f = Fixture::new();
        let mut owner = ServiceOwner::with_connector(
            f.profile(),
            f.config(),
            Box::new(|_, _| Err(HostError::Rejected)),
        );
        let rows = vec![
            [
                "m0".into(),
                "assistant".into(),
                "2026-11-06".into(),
                "older 🧭".into(),
            ],
            [
                "m1".into(),
                "assistant".into(),
                "2026-11-06".into(),
                "one".into(),
            ],
            [
                "m2".into(),
                "assistant".into(),
                "2026-11-06".into(),
                "two".into(),
            ],
        ];
        let action = serde_json::json!({"status":"complete","taskId":"fixture-history","before":{"loadedIds":["m1","m2"]},"after":{"loadedIds":["m0","m1","m2"]}});
        let file = f.0.join("profiles/run/benchmark-receipt.json");
        owner.handle.send(Command::Observation{receipt:serde_json::json!({"sequence":"1","view":{"taskId":"fixture-history"},"historyPrepend":action}),cache_rows:rows.clone(),stream_rows:vec![]}).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let first: serde_json::Value = loop {
            if let Ok(bytes) = fs::read(&file) {
                break serde_json::from_slice(&bytes).unwrap();
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        };
        use sha2::{Digest, Sha256};
        let hash = |value: serde_json::Value| {
            format!("{:x}", Sha256::digest(serde_json::to_vec(&value).unwrap()))
        };
        assert_eq!(
            first["historyPrepend"]["before"]["loadedIdsSha256"],
            hash(serde_json::json!(["m1", "m2"]))
        );
        assert_eq!(
            first["historyPrepend"]["before"]["contentSha256"],
            hash(serde_json::json!(rows[1..]))
        );
        assert_eq!(
            first["historyPrepend"]["after"]["contentSha256"],
            hash(serde_json::json!(rows))
        );
        owner.handle.send(Command::Observation{receipt:serde_json::json!({"sequence":"2","view":{"taskId":"fixture-stream-0"},"historyPrepend":action}),cache_rows:vec![],stream_rows:vec![]}).unwrap();
        let second: serde_json::Value = loop {
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            if value["sequence"] == "2" {
                break value;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(first["historyPrepend"], second["historyPrepend"]);
        let _ = owner.shutdown();
    }
}
