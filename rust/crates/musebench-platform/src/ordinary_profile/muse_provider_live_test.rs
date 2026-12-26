#[test]
#[ignore = "Uses paid Meta endpoints, requires explicit test clip and credential file"]
fn live_muse_provider_roundtrip() {
    use std::sync::Arc;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let dir = std::env::temp_dir().join(format!("mb-live-{:032x}", u128::from_le_bytes(nonce)));
    for part in ["fake-local", "fake-roaming"] {
        std::fs::create_dir_all(dir.join(part)).unwrap();
    }
    let profile = Arc::new(super::super::disposable_migration_profile(&dir));
    let key = Zeroizing::new(
        std::fs::read_to_string(std::env::var_os("MB_TEST_KEY_FILE").unwrap()).unwrap(),
    );
    let wav = std::fs::read(std::env::var_os("MB_TEST_WAV").unwrap()).unwrap();
    let pcm = live_test_clip(&wav);
    struct Cleanup(Arc<OrdinaryProfile>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = self.0.remove_voice_key();
        }
    }
    assert!(profile.voice_secret().is_err());
    profile
        .save_voice_key(key.trim_start_matches('\u{feff}'), "")
        .unwrap();
    let _guard = Cleanup(profile.clone());
    let secret = profile.voice_secret().unwrap();
    let requested = std::env::var("MB_TEST_FEATURES").unwrap();
    let mut passed = true;
    for feature in requested.split_whitespace() {
        match feature {
            "dictation-loop" | "spoken-loop" | "agent-loop" => {
                profile.set_voice_budget_cap(1).unwrap();
                test_voice_loop(&profile, feature, pcm);
            }
            "prompt" | "wav" | "PUSH_TO_TALK" | "ENDPOINTING" | "reply" => (),
            _ => panic!("Unknown live provider test"),
        }
    }
    assert!(!requested.trim().is_empty());
    if requested.contains("prompt") {
        let suffix = profile.suggest_prompt(
            "Can you please fix the typo in the",
            &AtomicBool::new(false),
        );
        println!(
            "prompt suffix length {}",
            suffix.as_ref().map_or(0, |s| s.len())
        );
        passed &= suffix.is_some();
    }
    if requested.contains("wav") {
        let roots = super::super::OrdinarySourceRoots::prepare(profile.clone())
            .ok()
            .unwrap();
        let result = super::super::work_transcription_http::submit_voice(
            &roots,
            &profile,
            &secret,
            "voice-native-test",
            &super::super::muse_dictation::pcm_wav(pcm, 24000),
            || true,
        );
        let ok = result.as_ref().is_ok_and(|(_, ts)| {
            ts.iter().any(|t| {
                t["text"]
                    .as_str()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains("button")
            })
        });
        println!("recording recognized button {ok} error {:?}", result.err());
        passed &= ok;
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for mode in ["PUSH_TO_TALK", "ENDPOINTING", "reply"] {
        if !requested.contains(mode) {
            continue;
        }
        let result=rt.block_on(async{tokio::time::timeout(Duration::from_secs(22),async{
            let reply=mode=="reply";
            let mut ws=voice_transport(if reply{CALL_ENDPOINT}else{ENDPOINT}).await?;
            let mut payload:Value=serde_json::from_str(&handshake(&secret)).unwrap();
            payload["mode"]=json!(mode);
            let cfg=CallSettings{minutes:1,idle:30,voice:"jade",language:"English",output:0};
            ws.send(Message::text(if reply{hello(&secret,cfg)}else{payload.to_string()})).await.map_err(|_|NETWORK)?;
            let Some(Ok(Message::Text(raw)))=ws.next().await else{return Err("no ack")};
            let ack:Value=serde_json::from_str(&raw).map_err(|_|NETWORK)?;
            if reply{
              if ack["type"]!="session.created"{return Err("voice handshake");}
              let body=json!({"type":"conversation.item.create","item":{"type":"instruction","role":"developer","content":[{"type":"input_text","text":"Read this aloud: The button is blue."}]}});
              for msg in [body,json!({"type":"response.create"})]{ws.send(Message::text(json!({"type":msg["type"],"message":msg}).to_string())).await.map_err(|_|NETWORK)?;}
            }else{
                if !ack["sessionId"].is_string(){return Err("asr handshake");}
                for chunk in pcm.chunks(3840).chain(std::iter::repeat_n(&[0u8;3840][..],14)){
                    ws.send(Message::binary(chunk.to_vec())).await.map_err(|_|NETWORK)?;
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
                ws.send(Message::text(r#"{"type":"endStream"}"#)).await.map_err(|_|NETWORK)?;
            }
            let mut speech=Speech::default();let mut parts=0;let mut samples=0;
            let c=RealtimeCall::default();let mut complete=false;
            while let Some(Ok(frame))=ws.next().await{
                let Message::Text(raw)=frame else{if frame.is_close(){break;}continue;};
                let event:Value=serde_json::from_str(&raw).map_err(|_|NETWORK)?;
                match event["type"].as_str(){
                    Some("error")=>return Err("provider error"),
                    Some("transcript")=>{parts+=1;if mode=="PUSH_TO_TALK"{speech.update(&event)?;}},
                    Some("speechComplete")=>{complete|=c.asr_event(&event)?.is_some_and(|s|s.to_lowercase().contains("button"));},
                    Some("response.output_audio.delta")=>{samples+=STANDARD.decode(event["message"]["delta"].as_str().ok_or(NETWORK)?).map_err(|_|NETWORK)?.len();},
                    Some("response.done")=>break,
                    _=>{}
                }
            }
            println!("{mode} transcripts={parts} complete={complete} pcm_bytes={samples}");
            Ok(if reply{samples>4000}else if mode=="ENDPOINTING"{complete}else{parts>1&&speech.done.to_lowercase().contains("button")})
        }).await});
        println!("{mode} {:?}", result);
        passed &= matches!(result, Ok(Ok(true)));
    }
    profile.remove_voice_key().unwrap();
    assert!(profile.voice_secret().is_err());
    assert!(passed);
}

// Only accept a short PCM fixture. Do not send INFO chunks or the rest of
// the local file if a recording has metadata following its audio data.
fn live_test_clip(wav: &[u8]) -> &[u8] {
    assert!(wav.starts_with(b"RIFF") && wav.get(8..12) == Some(b"WAVE"));
    let mut cursor = 12;
    let mut valid = false;
    while let Some(header) = wav.get(cursor..cursor + 8) {
        let n = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        let start = cursor + 8;
        let end = start.checked_add(n).unwrap();
        let body = wav.get(start..end).expect("invalid test WAV chunk");
        match &header[..4] {
            b"fmt " => {
                valid = body.len() >= 16
                    && body[..4] == [1, 0, 1, 0]
                    && body[4..8] == 24_000u32.to_le_bytes()
                    && body[12..16] == [2, 0, 16, 0];
            }
            b"data" => {
                assert!(valid && (2..=480000).contains(&n) && n % 2 == 0);
                return body;
            }
            _ => (),
        }
        cursor = end + (n & 1);
    }
    panic!("no PCM test clip");
}

// Same cadence as WinMM. Only the devices and window focus are simulated.
// The production transports, state machines, budget and key store are real.
struct PacedPcm<'a> {
    pcm: &'a [u8],
    next: Instant,
}
impl VoiceInput for PacedPcm<'_> {
    fn next(&mut self) -> Result<Option<Vec<u8>>> {
        if Instant::now() < self.next {
            return Ok(None);
        }
        self.next += Duration::from_millis(80);
        let n = self.pcm.len().min(3840);
        let mut data = vec![0; 3840];
        data[..n].copy_from_slice(&self.pcm[..n]);
        self.pcm = &self.pcm[n..];
        Ok(Some(data))
    }
    fn drain(self) -> Result<Vec<u8>> {
        Ok(Vec::new())
    }
}
#[derive(Default)]
struct CollectedAudio {
    data: Vec<u8>,
    last: Option<Instant>,
    packets: usize,
}
impl VoicePlayback for &std::cell::RefCell<CollectedAudio> {
    fn playing(&mut self) -> Result<bool> {
        Ok(false)
    }
    fn play(&mut self, bytes: Vec<u8>) -> Result<()> {
        let mut audio = self.borrow_mut();
        if bytes.is_empty() || bytes.len() % 2 != 0 || audio.data.len() + bytes.len() > 480000 {
            return Err(DEVICE);
        }
        audio.data.extend(bytes);
        audio.last = Some(Instant::now());
        audio.packets += 1;
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        self.borrow_mut().data.clear();
        Ok(())
    }
}
fn test_voice_loop(profile: &std::sync::Arc<OrdinaryProfile>, mode: &str, pcm: &[u8]) {
    use std::cell::{Cell, RefCell};
    let started = Instant::now();
    let open = || {
        Ok(PacedPcm {
            pcm,
            next: Instant::now() + Duration::from_millis(80),
        })
    };
    let budget = profile.voice_budget_status().unwrap();
    if mode == "dictation-loop" {
        let c = LiveVoice::default();
        let previews = RefCell::new(Vec::<String>::new());
        let active = || {
            if !c.finish.load(Ordering::Acquire) {
                let frame = c.snapshot();
                let mut seen = previews.borrow_mut();
                if !frame.words.is_empty() && seen.last() != Some(&frame.words) {
                    seen.push(frame.words);
                }
            }
            started.elapsed() < Duration::from_secs(25)
        };
        let words = profile
            .stream_voice_from(&c, active, open)
            .expect("dictation loop");
        let recording = c.recording_final.load(Ordering::Acquire);
        let seconds =
            profile.voice_budget_status().unwrap().dictation_seconds - budget.dictation_seconds;
        let words = words.to_lowercase();
        let once = words.matches("button").count() == 1
            && words.contains("blue")
            && words.contains("read");
        println!(
            "dictation-loop previews={} recording={recording} once={once} seconds={seconds}",
            previews.borrow().len()
        );
        assert!(once && recording && previews.borrow().len() >= 2 && seconds > 0);
        return;
    }
    let agent = mode == "agent-loop";
    let cfg = CallSettings {
        minutes: 1,
        idle: 30,
        voice: "jade",
        language: "English",
        output: 0,
    };
    let c = RealtimeCall::default();
    c.retain.store(true, Ordering::Release);
    c.agent.store(agent, Ordering::Release);
    let sink = RefCell::new(CollectedAudio::default());
    let delivered = Cell::new(0usize);
    let partial = Cell::new(false);
    let active = || {
        if !c.partial().is_empty() {
            partial.set(true);
        }
        if agent {
            if let Some(words) = c.take_agent_turn() {
                assert!(words.to_lowercase().contains("button"));
                delivered.set(delivered.get() + 1);
                assert!(c.take_agent_turn().is_none());
                // Use a deterministic local agent reply. No code execution or
                // Muse Code account is needed for this voice bridge test.
                c.muted.store(true, Ordering::Release);
                c.agent_answer("The button is blue.");
            }
        }
        if sink
            .borrow()
            .last
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(1500))
        {
            c.cancel.store(true, Ordering::Release);
        }
        started.elapsed() < Duration::from_secs(25) && !c.cancel.load(Ordering::Acquire)
    };
    let result = profile.call_with_devices(cfg, &c, active, open, |_| Ok(&sink));
    let audio = sink.into_inner();
    let audible = audio
        .data
        .chunks_exact(2)
        .any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 500);
    let captions = c.snapshot().1.to_lowercase();
    let correct = if agent {
        captions.contains("blue")
    } else {
        captions.contains("four") || captions.contains('4')
    };
    let seconds = profile.voice_budget_status().unwrap().call_seconds - budget.call_seconds;
    println!(
        "{mode} packets={} bytes={} audible={audible} turns={} partial={} caption_matches={correct} seconds={seconds} ok={}",
        audio.packets,
        audio.data.len(),
        delivered.get(),
        partial.get(),
        result.is_ok()
    );
    if let Err(e) = result {
        println!(
            "{mode} end={} cancelled={}",
            match e {
                CANCEL => "cancel",
                NETWORK => "network",
                DEVICE => "device",
                _ => "other",
            },
            c.cancel.load(Ordering::Acquire)
        );
    }
    result.expect("live conversation");
    assert!(partial.get() && c.cancel.load(Ordering::Acquire));
    assert!(audible && audio.data.len() > 4000 && seconds > 0);
    if agent {
        assert!(partial.get() && delivered.get() == 1);
    }
    if let Some(dir) = std::env::var_os("MB_TEST_REPLY_DIR") {
        use std::io::Write;
        let path = std::path::PathBuf::from(dir).join(format!("{mode}.wav"));
        std::fs::File::create_new(path)
            .unwrap()
            .write_all(&super::super::muse_dictation::pcm_wav(&audio.data, 24_000))
            .unwrap();
    }
    assert!(correct, "expected a matching spoken answer");
    assert!(
        c.partial().is_empty(),
        "clear live captions when the voice session ends"
    );
}

#[test]
fn spoken_turn_echo_can_precede_audio_without_raising_asr_limits() {
    use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};
    let normal = voice_socket_config(ENDPOINT);
    assert_eq!(normal.max_message_size, Some(EVENT_BYTES));
    assert_eq!(normal.max_frame_size, Some(EVENT_BYTES));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let (tx, rx) = tokio::io::duplex(8192);
        let mut server = WebSocketStream::from_raw_socket(tx, Role::Server, None).await;
        let mut client = WebSocketStream::from_raw_socket(
            rx,
            Role::Client,
            Some(voice_socket_config(CALL_ENDPOINT)),
        )
        .await;
        let send = async {
            for kind in ["conversation.item.added", "conversation.item.done"] {
                let event = json!({"type":kind,"message":{"item":{"audio":"A".repeat(300_000)}}});
                server.send(Message::text(event.to_string())).await.unwrap();
            }
            let response = json!({"type":"response.output_audio.delta","message":{"delta":"AAEC"}});
            server
                .send(Message::text(response.to_string()))
                .await
                .unwrap();
        };
        let receive = async {
            for _ in 0..2 {
                let echo = client.next().await.unwrap().unwrap();
                assert!(voice_event(echo.to_text().unwrap()).unwrap().is_none());
            }
            let audio = client.next().await.unwrap().unwrap();
            let event = voice_event(audio.to_text().unwrap()).unwrap().unwrap();
            assert_eq!(event["message"]["delta"], "AAEC");
        };
        futures_util::future::join(send, receive).await;
    });
    let too_big = json!({"type":"error","message":{"detail":"x".repeat(EVENT_BYTES)}}).to_string();
    assert!(voice_event(&too_big).is_err());
}
#[test]
fn ephemeral_voice_caption_is_bounded_and_never_becomes_a_request() {
    let c = RealtimeCall::default();
    c.update_live_caption(Some(&"あ".repeat(245))).unwrap();
    c.update_live_caption(Some("!")).unwrap();
    assert_eq!(c.partial(), format!("{}!", "あ".repeat(239)));
    assert!(c.take_agent_turn().is_none() && c.last_request().is_none());
    c.update_live_caption(None).unwrap();
    assert!(c.partial().is_empty() && c.snapshot().1.is_empty());
}

#[test]
fn hangup_clears_pending_turns_and_does_not_hide_failures() {
    let c = RealtimeCall::default();
    c.update_live_caption(Some("partial")).unwrap();
    *c.exchange.lock().unwrap() = AgentExchange::Ready("unconsumed".into());
    assert_eq!(c.end_session(Err(CANCEL)), Err(CANCEL));
    assert!(c.partial().is_empty() && c.take_agent_turn().is_none());
    c.cancel.store(true, Ordering::Release);
    assert_eq!(c.end_session(Err(CANCEL)), Ok(()));
    assert_eq!(c.end_session(Err(NETWORK)), Err(NETWORK));
    assert_eq!(c.end_session(Err(DEVICE)), Err(DEVICE));
}
