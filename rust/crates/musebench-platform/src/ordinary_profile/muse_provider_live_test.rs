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
    assert_eq!(&wav[..4], b"RIFF");
    let start = wav.windows(4).position(|x| x == b"data").unwrap() + 8;
    let pcm = &wav[start..];
    assert!(pcm.len() < 480000);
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
            let mut ws=voice_transport(if reply{"wss://api.meta.ai/v1/voice/realtime"}else{ENDPOINT}).await?;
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
