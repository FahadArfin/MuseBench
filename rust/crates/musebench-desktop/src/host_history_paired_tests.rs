// Real Node/Rust transport, synthetic fixture identity. No native owner authority.
// Run only under the root-owned, independently enforced 180-second outer Job.
// Timeout terminates the whole tree and is failure/unknown, never cleanup proof.
#[cfg(windows)]
mod history_paired {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TrySendError};

    // Tests compile against the current Actor. Reviewed inherent methods will
    // replace these unavailable fallbacks; no public admission is introduced.
    trait PairedUnavailable {
        fn h3_paired_request(&mut self, method: &str, params: Value) -> Result<(), HostError>;
        fn h3_paired_take(&mut self, method: &str) -> Option<Result<Value, HostError>>;
        fn h3_paired_event(&mut self) -> Option<Value>;
    }
    impl PairedUnavailable for Actor {
        fn h3_paired_request(&mut self, _: &str, _: Value) -> Result<(), HostError> {
            Err(HostError::Rejected)
        }
        fn h3_paired_take(&mut self, _: &str) -> Option<Result<Value, HostError>> {
            None
        }
        fn h3_paired_event(&mut self) -> Option<Value> {
            None
        }
    }
    struct FixturePipe {
        input: ChildStdin,
        output: Receiver<Vec<u8>>,
    }
    impl Pipe for FixturePipe {
        fn write(&mut self, frame: &[u8]) -> Result<(), HostError> {
            self.input
                .write_all(frame)
                .and_then(|_| self.input.flush())
                .map_err(|_| HostError::Disconnected)
        }
        fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, HostError> {
            match self.output.recv_timeout(timeout) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(RecvTimeoutError::Timeout) => Ok(None),
                Err(RecvTimeoutError::Disconnected) => Err(HostError::Disconnected),
            }
        }
        fn confirm_normal_exit(&mut self) -> Result<(), HostError> {
            Err(HostError::UnknownOutcome)
        }
        fn abort_fenced(&mut self) {}
    }
    struct FixtureChild {
        child: Child,
        cancelled: Arc<AtomicBool>,
        reader: Option<thread::JoinHandle<()>>,
    }
    impl FixtureChild {
        fn wait_clean(&mut self) -> bool {
            let deadline = Instant::now() + Duration::from_secs(12);
            loop {
                match self.child.try_wait() {
                    Ok(Some(status)) => return status.success(),
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    _ => return false,
                }
            }
        }
    }
    impl Drop for FixtureChild {
        fn drop(&mut self) {
            self.cancelled.store(true, AtomicOrdering::Release);
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }
    }
    fn launch() -> (FixtureChild, FixturePipe) { launch_with_activity(false) }
    fn launch_with_activity(activity: bool) -> (FixtureChild, FixturePipe) {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let mut child =
            Command::new(repo.join("artifacts/rust-migration/runtime-download/node.exe"))
                .arg(repo.join("test/helpers/history-h3-paired-source.mjs"))
                .args(if activity { vec!["--activity"] } else { vec![] })
                .current_dir(repo)
                .creation_flags(0x08000000)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap();
        let input = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let (tx, rx) = mpsc::sync_channel(8);
        let reader = thread::spawn(move || {
            let mut scratch = [0u8; 8192];
            loop {
                let n = match stdout.read(&mut scratch) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let mut bytes = scratch[..n].to_vec();
                loop {
                    match tx.try_send(bytes) {
                        Ok(()) => break,
                        Err(TrySendError::Disconnected(_)) => return,
                        Err(TrySendError::Full(b)) => {
                            if stop.load(AtomicOrdering::Acquire) {
                                return;
                            }
                            bytes = b;
                            thread::sleep(Duration::from_millis(2));
                        }
                    }
                }
            }
        });
        (
            FixtureChild {
                child,
                cancelled,
                reader: Some(reader),
            },
            FixturePipe { input, output: rx },
        )
    }
    fn ready(pipe: &mut FixturePipe) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut decoder = FrameDecoder::default();
        loop {
            assert!(Instant::now() < deadline, "fixture.ready deadline");
            if let Some(bytes) = pipe.read(Duration::from_millis(50)).unwrap() {
                let frames = decoder.push(&bytes).unwrap();
                if !frames.is_empty() {
                    assert_eq!(
                        frames.len(),
                        1,
                        "fixture-ready must precede normal host traffic"
                    );
                    assert_eq!(frames[0]["kind"], "fixture.ready");
                    return frames.into_iter().next().unwrap();
                }
            }
        }
    }
    fn wait_response(actor: &mut Actor, method: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(result) = actor.h3_paired_take(method) {
                return result.unwrap();
            }
            assert!(
                Instant::now() < deadline,
                "actual H3 {method} deadline, state {:?}",
                actor.h3_fixture_state()
            );
            actor.pump().unwrap();
        }
    }
    fn request(actor: &mut Actor, method: &str, params: Value) -> Value {
        actor
            .h3_paired_request(method, params)
            .expect("actual H3 route unavailable");
        wait_response(actor, method)
    }
    fn ack(actor: &mut Actor, result: &Value) {
        let serial = result["sourceSerial"]
            .as_str()
            .expect("source-minted serial");
        actor.h3_fixture_ack(serial).expect("exact ACK dispatch");
        let deadline = Instant::now() + Duration::from_secs(15);
        while actor.h3_fixture_state().1 != 0 {
            assert!(
                Instant::now() < deadline,
                "actual exact ACK response deadline"
            );
            actor.pump().unwrap();
        }
    }
    #[test]
    fn real_paired_source_bind_read_ack_and_event_remain_synthetic() {
        let (mut child, mut pipe) = launch();
        let metadata = ready(&mut pipe);
        let generation = metadata["generation"].as_str().unwrap().to_owned();
        let target = metadata["target"].clone();
        assert!(target["projectId"].is_string() && target["taskId"].is_string());
        let handle = HostHandle::new(generation.clone()).unwrap();
        let lifecycle = handle.budget.try_reserve(LIFECYCLE_BYTES).unwrap();
        let (control, _ui) = app_control::channel(generation.clone());
        let mut actor = Actor::new(Box::new(pipe), handle, control, lifecycle, generation).unwrap();
        actor
            .lifecycle_request(
                "lifecycle-hello",
                CodeOperation::Hello(HelloParams {
                    capabilities: vec![HelloParamsCapabilitiesItem::CodeFixtureV1],
                }),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(response) = actor.lifecycle.take_response("lifecycle-hello") {
                match response.unwrap().result {
                    Some(CodeResult::Hello(CodeData::Inline(h)))
                        if h.protocol == 2
                            && h.capabilities.fixture
                            && !h.capabilities.real_providers =>
                    {
                        break
                    }
                    other => panic!("unexpected actual hello: {other:?}"),
                }
            }
            assert!(Instant::now() < deadline, "actual Code hello deadline");
            actor.pump().unwrap();
        }
        let bind = request(&mut actor, "bind", json!({"targets":[target.clone()]}));
        assert_eq!(bind["lease"]["targets"], json!([target.clone()]));
        ack(&mut actor, &bind);
        let observation = request(&mut actor, "observe", json!({}));
        let stamp = observation["observations"][0]["historyRevision"].clone();
        assert_eq!(stamp["status"], "current");
        ack(&mut actor, &observation);
        let page = request(
            &mut actor,
            "readPage",
            json!({"taskId":target["taskId"],"expectedHistoryRevision":stamp,"pageSize":20}),
        );
        let message = page["page"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["bodyRef"].is_string())
            .expect("actual persisted body reference")
            .clone();
        ack(&mut actor, &page);
        let body = request(
            &mut actor,
            "readBody",
            json!({"bodyRef":message["bodyRef"]}),
        );
        assert_eq!(
            body["chunk"]["bodyBindingSha256"],
            message["bodyBindingSha256"]
        );
        assert_eq!(
            body["chunk"]["totalUtf16Length"],
            message["totalUtf16Length"]
        );
        assert_eq!(body["chunk"]["offset"], 0);
        let text = body["chunk"]["text"]
            .as_str()
            .filter(|s| !s.is_empty())
            .expect("actual body text");
        assert_eq!(
            body["chunk"]["chunkSha256"],
            format!("{:x}", Sha256::digest(text.as_bytes()))
        );
        assert!(
            text.encode_utf16().count() <= message["totalUtf16Length"].as_u64().unwrap() as usize
        );
        ack(&mut actor, &body);
        actor
            .lifecycle_request(
                "lifecycle-snapshot",
                CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let event = loop {
            if let Some(event) = actor.h3_paired_event() {
                break event;
            }
            assert!(
                Instant::now() < deadline,
                "actual snapshot-caused history event deadline"
            );
            actor.pump().unwrap();
        };
        assert_eq!(event["cause"]["kind"], "code-snapshot");
        assert_eq!(event["cause"]["requestId"], "lifecycle-snapshot");
        ack(&mut actor, &event);
        let close = request(&mut actor, "close", json!({}));
        assert_eq!(close["admissionClosed"], true);
        assert_eq!(close["pendingReads"], 0);
        drop(actor); // closes stdin and asks the actual fixture to drain
        assert!(
            child.wait_clean(),
            "actual source drain/child exit unconfirmed"
        );
    }
    fn run_measurement_traffic(actor:&mut Actor,admission:&MeasurementHistoryAdmission,duration:Duration) {
        let start=Instant::now();let mut last_refresh=start-Duration::from_secs(1);let mut refresh=None;let mut refreshes=0;
        let mut ack:Option<String>=None;let mut latest_ack=None;let mut invalidations=0;
        let mut history:Option<String>=None;let mut pages=0;let mut cursor:Option<String>=None;
        let mut command:Option<String>=None;let mut switches=0;let mut snapshot:Option<Value>=None;
        while start.elapsed()<duration {
            actor.dispatch().unwrap();actor.pump().expect("actual paired actor fenced");
            if let Some(event)=actor.handle.take_invalidation(){latest_ack=Some(event.revision);invalidations+=1;}
            if let Some(id)=ack.as_ref(){if let Some(result)=actor.handle.take_response(id){result.unwrap();ack=None;}}
            if ack.is_none(){if let Some(revision)=latest_ack.take(){ack=Some(actor.handle.submit(CodeOperation::StateAck(StateAckParams{revision})).unwrap());}}
            if let Some(token)=refresh {if let Some(_)=actor.handle.measurement_history_refresh(token).expect("history refresh failed"){refresh=None;refreshes+=1;}}
            if refresh.is_none()&&last_refresh.elapsed()>=Duration::from_millis(100)&&actor.handle.measurement_history_baseline().unwrap().is_some(){refresh=Some(actor.handle.request_measurement_history_refresh().unwrap());last_refresh=Instant::now();}
            if let Some(id)=history.as_ref(){if let Some(result)=actor.handle.take_response(id){let response=serde_json::to_value(result.unwrap()).unwrap();let rows=response["result"]["messages"].as_array().expect("history page");assert_eq!(rows.len(),100);cursor=response["result"]["nextCursor"].as_str().map(str::to_owned);pages+=1;history=None;}}
            if pages<2&&history.is_none()&&start.elapsed()>=Duration::from_millis(2500+pages*500){history=Some(actor.handle.submit(CodeOperation::HistoryRead(HistoryReadParams{task_id:admission.task_id.clone(),cursor:cursor.clone(),page_size:Some(100)})).unwrap());}
            if let Some(id)=command.as_ref(){if let Some(result)=actor.handle.take_response(id){let response=serde_json::to_value(result.unwrap()).unwrap();if snapshot.is_none(){assert!(response.get("error").is_none());snapshot=Some(response["result"].clone());}else{assert_eq!(response["result"]["outcome"],"applied","actual task switch must be applied");snapshot=None;switches+=1;}command=None;}}
            if command.is_none()&&switches<2&&start.elapsed()>=Duration::from_millis(500+switches*1500){
                let operation=if let Some(value)=snapshot.as_ref(){let params=serde_json::from_value(json!({"target":value["active"],"expected":{"selection":value["selection"]},"id":if switches==0{"fixture-stream-0"}else{"fixture-history"}})).unwrap();CodeOperation::CodeTaskSelect(params)}else{CodeOperation::CodeSnapshot(CodeSnapshotParams{})};
                command=Some(actor.handle.submit(operation).unwrap());
            }
        }
        assert_eq!(pages,2);assert_eq!(switches,2);assert!(invalidations>=30);assert!(refreshes>=5);
        eprintln!("paired-measurement: pages={pages} switches={switches} invalidations={invalidations} refreshes={refreshes}");
        actor.h3_close_measurement().expect("actual H3 source must drain before actor close");
    }
    #[test]
    fn real_paired_measurement_actor_sustains_streams_history_and_refreshes() {
        let (mut child, mut pipe) = launch_with_activity(true);
        let metadata = ready(&mut pipe);
        let generation = metadata["generation"].as_str().unwrap().to_owned();
        let target = metadata["target"].clone();
        let handle = HostHandle::new(generation.clone()).unwrap();
        let lifecycle = handle.budget.try_reserve(LIFECYCLE_BYTES).unwrap();
        let (control, _ui) = app_control::channel(generation.clone());
        let mut actor = Actor::new(Box::new(pipe), handle, control, lifecycle, generation.clone()).unwrap();
        actor.lifecycle_request("lifecycle-hello", CodeOperation::Hello(HelloParams {
            capabilities: vec![HelloParamsCapabilitiesItem::CodeFixtureV1],
        })).unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while actor.lifecycle.take_response("lifecycle-hello").is_none() {
            assert!(Instant::now() < deadline, "hello deadline"); actor.pump().unwrap();
        }
        let admission = MeasurementHistoryAdmission {
            source_owner_id:"fixture-source".into(), source_generation:generation,
            project_id:target["projectId"].as_str().unwrap().into(),
            task_id:target["taskId"].as_str().unwrap().into(),
        };
        actor.measurement_history=Some(admission.clone());
        actor.h3_begin_measurement_bind(&admission).unwrap();
        actor.handle.shared.lock().unwrap().ready=true;
        run_measurement_traffic(&mut actor,&admission,Duration::from_secs(8));
        drop(actor);
        assert!(child.wait_clean(),"paired source drain unconfirmed");
    }
    // Prepare a fresh synthetic case with test/helpers/history-h3-broker-prepare.mjs.
    // Run this ignored test under an externally owned Job with all three fixed
    // MUSEBENCH_H3_BROKER_CASE / SEALED_EXE / SEALED_MANIFEST values supplied.
    #[test]
    #[ignore = "requires a sealed package, fresh fixture, and externally owned Job"]
    fn sealed_broker_measurement_actor_sustains_source_traffic() {
        use musebench_platform::{artifact::validate_launch,profile::PilotProfile,process::OwnedHost};
        let case=std::env::var_os("MUSEBENCH_H3_BROKER_CASE").expect("fresh synthetic broker case required");
        let case:Value=serde_json::from_slice(&std::fs::read(case).unwrap()).unwrap();
        let root=PathBuf::from(case["root"].as_str().unwrap());
        let data=PathBuf::from(case["profile"].as_str().unwrap());
        let generation=case["generation"].as_str().unwrap().to_owned();
        let exe=PathBuf::from(std::env::var_os("MUSEBENCH_H3_SEALED_EXE").expect("sealed fixture executable"));
        let hash=std::env::var("MUSEBENCH_H3_SEALED_MANIFEST").expect("sealed fixture manifest hash");
        let args=vec!["--expected-manifest-sha256".to_owned(),hash];
        let package=validate_launch(&exe,&args).expect("exact sealed package");
        let profile=Arc::new(PilotProfile::open(&root,&data).expect("disposable profile"));
        let bootstrap=json!({"kind":"measurement.bootstrap","version":1,"nonce":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","planBase64":case["planBase64"],"planSha256":case["planSha256"],"phaseId":case["phaseId"],"applicationOwner":{"id":"fixture-actor","generation":generation,"pid":std::process::id(),"createdAt":"2026-11-09T00:00:00.000Z"}});
        let mut raw=serde_json::to_vec(&bootstrap).unwrap();
        let mut host=OwnedHost::launch_measurement(profile,package,generation.clone(),Instant::now()).expect("sealed owned broker launch");
        let ready=host.exchange_measurement(&mut raw).expect("sealed broker measurement exchange");
        // These synthetic UI receipts release only the disposable source clock;
        // they do not assert UI readiness or benchmark acceptance.
        let phase=data.join("continuation-phase-v3");
        let armed=std::fs::read(phase.join("armed.json")).unwrap();let armed_value:Value=serde_json::from_slice(&armed).unwrap();
        let ui_ready=json!({"schemaVersion":1,"scope":armed_value["scope"],"kind":"ui-ready","binding":armed_value["binding"],"sequence":1,"predecessorSha256":null,"sourceReceiptSha256":format!("{:x}",Sha256::digest(&armed)),"payload":{"readinessReceiptSha256":"a".repeat(64)}});
        let mut ready_bytes=serde_json::to_vec(&ui_ready).unwrap();ready_bytes.push(b'\n');
        std::fs::write(phase.join("ui-ready.json"),&ready_bytes).unwrap();std::fs::write(phase.join("ui-ready.json.ready"),[]).unwrap();
        let deadline=Instant::now()+Duration::from_secs(10);while !phase.join("active.json.ready").exists(){assert!(Instant::now()<deadline,"source phase active deadline");thread::sleep(Duration::from_millis(10));}
        let active=std::fs::read(phase.join("active.json")).unwrap();
        let started=json!({"schemaVersion":1,"scope":armed_value["scope"],"kind":"ui-started","binding":armed_value["binding"],"sequence":2,"predecessorSha256":format!("{:x}",Sha256::digest(&ready_bytes)),"sourceReceiptSha256":format!("{:x}",Sha256::digest(&active)),"payload":{"phaseStartReceiptSha256":"b".repeat(64),"uiElapsedMs":0}});
        let mut started_bytes=serde_json::to_vec(&started).unwrap();started_bytes.push(b'\n');
        std::fs::write(phase.join("ui-started.json"),started_bytes).unwrap();std::fs::write(phase.join("ui-started.json.ready"),[]).unwrap();
        let handle=HostHandle::new(generation.clone()).unwrap();let lifecycle=handle.budget.try_reserve(LIFECYCLE_BYTES).unwrap();let(control,_ui)=app_control::channel(generation.clone());
        let mut actor=Actor::new(Box::new(host),handle,control,lifecycle,generation.clone()).unwrap();
        actor.lifecycle_request("lifecycle-hello",CodeOperation::Hello(HelloParams{capabilities:vec![HelloParamsCapabilitiesItem::CodeFixtureV1]})).unwrap();
        let deadline=Instant::now()+Duration::from_secs(15);while actor.lifecycle.take_response("lifecycle-hello").is_none(){assert!(Instant::now()<deadline);actor.pump().unwrap();}
        let admission=MeasurementHistoryAdmission{source_owner_id:ready.source_owner_id,source_generation:generation,project_id:"fixture-project-history".into(),task_id:"fixture-history".into()};
        actor.measurement_history=Some(admission.clone());actor.h3_begin_measurement_bind(&admission).unwrap();actor.handle.shared.lock().unwrap().ready=true;
        run_measurement_traffic(&mut actor,&admission,Duration::from_secs(13));
        actor.lifecycle_request("lifecycle-shutdown",CodeOperation::Shutdown(ShutdownParams{reason:None})).unwrap();
        let deadline=Instant::now()+Duration::from_secs(15);
        loop {
            if let Some(response)=actor.lifecycle.take_response("lifecycle-shutdown") {
                assert!(matches!(response.unwrap().result,Some(CodeResult::Shutdown(CodeData::Inline(receipt))) if receipt.persistence_drained&&receipt.termination=="owner-must-confirm"));
                break;
            }
            assert!(Instant::now()<deadline);actor.pump().unwrap();
        }
        let deadline=Instant::now()+OPERATION_TIMEOUT;
        loop {
            match actor.pipe.read(Duration::from_millis(5)) {
                Ok(Some(bytes))=>assert!(actor.decoder.push(&bytes).unwrap().is_empty(),"no post-shutdown frames"),
                Ok(None)=>assert!(Instant::now()<deadline,"terminal EOF deadline"),
                Err(_)=>break,
            }
        }
        actor.decoder.finish().expect("no partial terminal frame");
        actor.pipe.confirm_normal_exit().expect("sealed source and broker normal exit");
    }
    #[test]
    fn actual_actor_holds_separate_completed_response_budget_until_taken() {
        let (mut actor, queue, writes) = history_actor();
        actor
            .h3_paired_request(
                "bind",
                json!({"targets":[{"projectId":"project-a","taskId":"task-a"}]}),
            )
            .unwrap();
        let wire = writes.lock().unwrap().last().cloned().unwrap();
        let req: Value = serde_json::from_slice(&wire[4..]).unwrap();
        let response = json!({"protocol":2,"generation":"generation","contract":"native-code-history-v1","endpointVersion":1,"kind":"history.native.response","domain":"code-history","requestId":req["requestId"],"method":"bind","result":{"lease":{"leaseId":H3_LEASE,"sourceOwnerEpoch":"22222222-2222-4222-8222-222222222222","storeGeneration":H3_STORE,"targets":[{"projectId":"project-a","taskId":"task-a"}]},"sourceSerial":"1","observations":[{"target":{"projectId":"project-a","taskId":"task-a"},"historyRevision":{"status":"current","storeGeneration":H3_STORE,"taskId":"task-a","taskRevision":0,"databaseEpoch":0}}]}});
        let encoded = h3_wire(&response.to_string());
        let encoded_len = encoded.len();
        queue.lock().unwrap().push_back(Ok(encoded));
        actor.pump().unwrap();
        assert_eq!(actor.h3_fixture_state().0, Some(1));
        let held = actor.handle.budget.snapshot().1;
        assert!(actor.h3_paired_take("bind").unwrap().is_ok());
        let released = actor.handle.budget.snapshot().1;
        assert_eq!(
            held - released,
            encoded_len,
            "completed response owns its own reservation until consumption"
        );
        assert_eq!(
            actor.h3_fixture_state().1,
            1,
            "taking a result does not ACK its source serial"
        );
    }
    #[test]
    fn request_capacity_is_reserved_before_any_frame_is_sent() {
        let (mut actor, _queue, writes) = history_actor();
        actor.h3_fixture_admit().unwrap();
        let used = actor.handle.budget.snapshot().1;
        let _pressure = actor
            .handle
            .budget
            .try_reserve(8 * 1024 * 1024 - used - 196_607)
            .unwrap();
        let before = actor.handle.budget.snapshot();
        assert!(actor.h3_paired_request("observe", json!({})).is_err());
        assert!(
            writes.lock().unwrap().is_empty(),
            "a request without pre-serialization capacity must not reach the pipe"
        );
        assert_eq!(actor.handle.budget.snapshot(), before);
    }
}
