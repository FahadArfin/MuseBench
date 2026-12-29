use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{cell::UnsafeCell, collections::VecDeque};
use windows::{Win32::Media::Audio::*, core::PSTR};

const DEVICE: &str = "Audio device unavailable. Check your headset before reconnecting.";
const HEADER: u32 = size_of::<WAVEHDR>() as u32;
pub fn headset_outputs() -> Vec<(u32, String)> {
    let mut out = vec![(WAVE_MAPPER, "Windows default".to_owned())];
    for i in 0..unsafe { waveOutGetNumDevs() }.min(64) {
        let mut caps = WAVEOUTCAPSW::default();
        if unsafe { waveOutGetDevCapsW(i as usize, &mut caps, size_of::<WAVEOUTCAPSW>() as u32) }
            == 0
        {
            let name = caps.szPname;
            out.push((
                i,
                String::from_utf16_lossy(&name)
                    .trim_end_matches('\0')
                    .to_owned(),
            ));
        }
    }
    out
}
struct Packet {
    header: Box<UnsafeCell<WAVEHDR>>,
    data: Zeroizing<Vec<u8>>,
}
struct Speaker {
    out: HWAVEOUT,
    queued: VecDeque<Packet>,
}
impl Speaker {
    fn open(id: u32) -> Result<Self> {
        let format = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: 1,
            nSamplesPerSec: 24000,
            nAvgBytesPerSec: 48000,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut out = HWAVEOUT::default();
        if unsafe { waveOutOpen(Some(&mut out), id, &format, None, None, CALLBACK_NULL) } != 0 {
            return Err(DEVICE);
        }
        Ok(Self {
            out,
            queued: VecDeque::new(),
        })
    }
    fn reap(&mut self) -> Result<()> {
        while let Some(p) = self.queued.front() {
            match unsafe { waveOutUnprepareHeader(self.out, p.header.get(), HEADER) } {
                0 => {
                    self.queued.pop_front();
                }
                WAVERR_STILLPLAYING => break,
                _ => return Err(DEVICE),
            }
        }
        Ok(())
    }
    fn play(&mut self, bytes: Vec<u8>) -> Result<()> {
        self.reap()?;
        let mut data = Zeroizing::new(bytes);
        if data.is_empty()
            || data.len() % 2 != 0
            || self.queued.len() >= 160
            || self.queued.iter().map(|p| p.data.len()).sum::<usize>() + data.len() > 480000
        {
            return Err("Voice playback exceeded its buffer limit.");
        }
        let header = Box::new(UnsafeCell::new(WAVEHDR {
            lpData: PSTR(data.as_mut_ptr()),
            dwBufferLength: data.len() as u32,
            ..Default::default()
        }));
        let ptr = header.get();
        // The driver borrows both stable allocations until successful unprepare.
        if unsafe { waveOutPrepareHeader(self.out, ptr, HEADER) } != 0 {
            return Err(DEVICE);
        }
        self.queued.push_back(Packet { header, data });
        if unsafe { waveOutWrite(self.out, ptr, HEADER) } != 0 {
            return Err(DEVICE);
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        if unsafe { waveOutReset(self.out) } != 0 {
            return Err(DEVICE);
        }
        self.reap()
    }
}
trait VoicePlayback {
    fn playing(&mut self) -> Result<bool>;
    fn play(&mut self, bytes: Vec<u8>) -> Result<()>;
    fn flush(&mut self) -> Result<()>;
}
impl VoicePlayback for Speaker {
    fn playing(&mut self) -> Result<bool> {
        self.reap()?;
        Ok(!self.queued.is_empty())
    }
    fn play(&mut self, bytes: Vec<u8>) -> Result<()> {
        Speaker::play(self, bytes)
    }
    fn flush(&mut self) -> Result<()> {
        Speaker::flush(self)
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        let _ = self.flush();
        // A failed driver reset must not leave Windows pointing at freed memory.
        for p in self.queued.drain(..) {
            std::mem::forget(p);
        }
        unsafe {
            waveOutClose(self.out);
        }
    }
}
pub fn headset_test(id: u32) -> Result<()> {
    let mut speaker = Speaker::open(id)?;
    let pcm = (0..9600)
        .flat_map(|i| {
            let t = i as f32 / 24000.;
            ((t * 440. * std::f32::consts::TAU).sin().mul_add(2400., 0.) as i16).to_le_bytes()
        })
        .collect();
    speaker.play(pcm)?;
    std::thread::sleep(Duration::from_millis(480));
    speaker.reap()?;
    if speaker.queued.is_empty() {
        Ok(())
    } else {
        Err(DEVICE)
    }
}
#[derive(Default)]
pub struct RealtimeCall {
    pub agent:AtomicBool,
    exchange: Mutex<AgentExchange>,
    partial:Mutex<String>,
    levels: Mutex<[[u8; 4]; 28]>,
    pub cancel: AtomicBool,
    pub retain: AtomicBool,
    pub muted: AtomicBool,
    pub seconds: std::sync::atomic::AtomicU64,
    last_request: Mutex<Option<String>>,
    state: Mutex<(&'static str, String)>,
}
include!("muse_agent_voice.rs");
impl RealtimeCall {
    pub fn snapshot(&self) -> (&'static str, String) {
        self.state.lock().map(|v| v.clone()).unwrap_or_default()
    }
    /// Only a complete, opt-in microphone transcript can become a draft.
    pub fn last_request(&self) -> Option<String> {
        self.last_request.lock().ok()?.clone()
    }
    fn phase(&self, value: &'static str) {
        if let Ok(mut state) = self.state.lock() {
            state.0 = value;
        }
    }
    fn caption(&self, who: &str, words: &str) {
        if !self.retain.load(Ordering::Acquire) {
            return;
        }
        if who == "You · " {
            if let Ok(mut request) = self.last_request.lock() {
                *request = (!words.trim().is_empty() && words.len() <= 16_000).then(|| words.to_owned());
            }
        }
        if let Ok(mut state) = self.state.lock() {
            let s = &mut state.1;
            s.push_str(who);
            s.extend(words.chars().take(4096));
            s.push('\n');
            while s.len() > 24000 {
                let end = s.find('\n').unwrap_or(s.len() - 1);
                s.drain(..=end);
            }
        }
    }
}
#[derive(Clone, Copy)]
pub struct CallSettings {
    pub minutes: u64,
    pub idle: u64,
    pub voice: &'static str,
    pub language: &'static str,
    pub output: u32,
}
fn hello(secret: &VoiceSecret, cfg: CallSettings) -> String {
    let mut msg = json!({"model":"muse-realtime-voice-1.0","session":{
    "instructions":format!("Speak in {}. Keep replies brief. This call is conversational only. You cannot access the project, approve or perform actions.",cfg.language),
    "audio":{"input":{"format":{"type":"audio/pcm","rate":24000},"turn_detection":{"create_response":true,"vad_settings":{"type":"native_vad","endpointing_delay_ms":600}}},
    "output":{"voice":cfg.voice,"format":{"type":"audio/pcm","rate":24000}}}}});
    if !secret.hosted {
        msg["authorization"] = json!({"access_token":secret.key.as_str()});
    }
    msg.to_string()
}
// Do not deserialize or retain a second copy of microphone data. Only
// playback deltas are allowed to expand the normal JSON decoding budget.
fn voice_event(raw: &str) -> Result<Option<Value>> {
    #[derive(serde::Deserialize)]
    struct EventKind<'a> {
        #[serde(rename = "type")]
        kind: &'a str,
    }
    let tag: EventKind<'_> = serde_json::from_str(raw).map_err(|_| NETWORK)?;
    match tag.kind {
        "conversation.item.added" | "conversation.item.done" => return Ok(None),
        "response.output_audio.delta" if raw.len() <= 640_000 + EVENT_BYTES => (),
        _ if raw.len() > EVENT_BYTES => return Err(NETWORK),
        _ => (),
    }
    serde_json::from_str(raw).map(Some).map_err(|_| NETWORK)
}

impl RealtimeCall {
    pub fn levels(&self) -> [u8; 28] {
        self.waveform().map(|frame| frame.into_iter().max().unwrap_or_default())
    }

    pub fn waveform(&self) -> [[u8; 4]; 28] {
        if self.muted.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire) {
            return [[0; 4]; 28];
        }
        self.levels.lock().map(|v| *v).unwrap_or_default()
    }

    fn meter(&self, pcm: &[u8]) {
        if let Ok(mut levels) = self.levels.lock() {
            for frame in pcm.chunks(3840) {
                push_voice_level(frame, &mut levels);
            }
        }
    }

    fn end_session(&self, result: Result<()>) -> Result<()> {
        if let Ok(mut levels) = self.levels.lock() { levels.fill([0; 4]); }
        // An explicit hang-up may race the device or socket poll. Do not
        // turn it into a failure or leave a late agent turn for the UI.
        let _ = self.update_live_caption(None);
        if let Ok(mut slot) = self.exchange.lock() {
            *slot = AgentExchange::Listening;
        }
        match result {
            Err(CANCEL) if self.cancel.load(Ordering::Acquire) => Ok(()),
            other => other,
        }
    }

    // This is the current on-screen utterance, separate from the optional
    // saved transcript. A final revision replaces its partials atomically.
    fn replace_live_caption(&self, text: &str) -> Result<()> {
        let start = text.char_indices().rev().nth(239).map_or(0, |(i, _)| i);
        let mut preview = self.partial.lock().map_err(|_| NETWORK)?;
        preview.clear();
        preview.push_str(&text[start..]);
        Ok(())
    }

    fn update_live_caption(&self, delta: Option<&str>) -> Result<()> {
        let mut preview = self.partial.lock().map_err(|_| NETWORK)?;
        if let Some(text) = delta {
            preview.push_str(text);
            if let Some((start, _)) = preview.char_indices().rev().nth(239) {
                preview.drain(..start);
            }
        } else {
            preview.clear();
        }
        Ok(())
    }
}

fn expired(seconds: u64, silent: u64, cfg: CallSettings) -> bool {
    seconds >= cfg.minutes * 60 || silent >= cfg.idle
}
impl OrdinaryProfile {
    pub fn realtime_call(&self, hwnd: isize, cfg: CallSettings, c: &RealtimeCall) -> Result<()> {
        self.call_with_devices(
            cfg, c, || voice_foreground(hwnd, &c.cancel), capture::Mic::open, Speaker::open,
        )
    }

    fn call_with_devices<M: VoiceInput, S: VoicePlayback>(
        &self,
        cfg: CallSettings,
        c: &RealtimeCall,
        active: impl Fn() -> bool,
        open_mic: impl Fn() -> Result<M>,
        open_speaker: impl FnOnce(u32) -> Result<S>,
    ) -> Result<()> {
        if !matches!(cfg.minutes, 1 | 5 | 10)
            || !matches!(cfg.idle, 30 | 60 | 120)
            || !matches!(cfg.voice, "jade" | "rain")
        {
            return Err(CANCEL);
        }
        if !active() {
            return Err(CANCEL);
        }
        static AUDIO: Mutex<()> = Mutex::new(());
        let _reservation = AUDIO
            .try_lock()
            .map_err(|_| "Finish your other call first.")?;
        let secret = self.active_voice_secret()?;
        let mut output = open_speaker(cfg.output)?;
        if c.agent.load(Ordering::Acquire){
            return c.end_session(self.agent_voice(cfg, c, &secret, &mut output, &active, open_mic));
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| NETWORK)?;
        let reservation = super::super::voice_budget::Reservation::for_voice(self, &secret, super::super::voice_budget::Kind::Call, cfg.minutes * 60)?;
        let connected = std::cell::Cell::new(None::<Instant>);
        let result = rt.block_on(async{
        let started=Instant::now();
        let connect=async{
            let mut ws=voice_transport(CALL_ENDPOINT, &secret).await?;
            if !active()||self.active_voice_secret()?.key!=secret.key{return Err(CANCEL);}
            ws.send(Message::text(hello(&secret,cfg))).await.map_err(|_|NETWORK)?;
            let mut ready=false;
            let mut mic=None;
            let mut interrupted=false;
            let mut reply_caption = false;
            let mut counter=0u64;
            let mut last=Instant::now();
            let mut device_tick=last;
            loop {
                if !active() { return Err(CANCEL); }
                let muted=c.muted.load(Ordering::Acquire);
                if ready{
                    if expired(started.elapsed().as_secs(),last.elapsed().as_secs(),cfg){return Ok(());}
                    if muted{if mic.take().is_some(){c.update_live_caption(None)?;}}else if mic.is_none(){mic=Some(open_mic()?);device_tick=Instant::now();}
                    let playing=output.playing()?;
                    c.phase(if muted{"Muted"}else if playing{"Speaking"}else{"Listening"});
                    let chunk=if let Some(input)=mic.as_mut(){
                        if device_tick.elapsed()>Duration::from_secs(3){return Err(DEVICE);}
                        input.next()?
                    }else if device_tick.elapsed()>=Duration::from_millis(80){Some(vec![0u8;3840])}else{None};
                    if let Some(pcm)=chunk{
                        device_tick=Instant::now();
                        if !active(){return Err(CANCEL);}
                        if !muted && c.muted.load(Ordering::Acquire){continue;}
                        if !playing { c.meter(&pcm); }
                        counter+=1;
                        let kind="input_audio_buffer.append";
                        let payload=json!({"event_id":format!("voice_{counter}"),"type":kind,"message":{"type":kind,"audio":STANDARD.encode(pcm)}});
                        tokio::time::timeout(Duration::from_secs(2),ws.send(Message::text(payload.to_string()))).await.map_err(|_|NETWORK)?.map_err(|_|NETWORK)?;
                    }
                }else if started.elapsed()>Duration::from_secs(12){return Err(NETWORK);}
                let Ok(frame)=tokio::time::timeout(Duration::from_millis(8),ws.next()).await else{continue};
                let frame=frame.ok_or(NETWORK)?.map_err(|_|NETWORK)?;
                let Message::Text(raw)=frame else{if matches!(frame,Message::Ping(_)|Message::Pong(_)){continue;}return Err(NETWORK);};
                let Some(value)=voice_event(&raw)? else {continue;};
                let kind=value["type"].as_str().ok_or(NETWORK)?;
                if !ready && kind!="session.created"{return Err(NETWORK);}
                let m=&value["message"];
                match kind{
                    "session.created" if !ready=>{ready=true;last=Instant::now();connected.set(Some(last));},
                    "response.created"=>{interrupted=false;reply_caption=false;},
                    "input_audio_buffer.speech_started"=>{
                        reply_caption = false;
                        c.update_live_caption(None)?;
                        interrupted=true; last=Instant::now(); output.flush()?;
                    },
                    "conversation.item.input_audio_transcription.delta"=>{
                        last=Instant::now();
                        if let Some(text)=m["delta"].as_str().filter(|_| !muted && !reply_caption) {
                            c.update_live_caption(Some(text))?;
                        }
                    },
                    "response.output_audio.delta" if !interrupted=>{
                        last=Instant::now();
                        let pcm = STANDARD.decode(m["delta"].as_str().ok_or(NETWORK)?).map_err(|_|NETWORK)?;
                        c.meter(&pcm);
                        output.play(pcm)?;
                    }
                    "conversation.item.input_audio_transcription.completed"=>{
                        last=Instant::now();
                        if let Some(text) = m["transcript"].as_str() {
                            if !reply_caption && !muted { c.replace_live_caption(text)?; }
                            c.caption("You · ",text);
                        }
                    },
                    "response.output_audio_transcript.delta" if !interrupted => {
                        if let Some(text) = m["delta"].as_str().filter(|s| !s.is_empty()) {
                            if reply_caption { c.update_live_caption(Some(text))?; }
                            else { c.replace_live_caption(text)?; }
                            reply_caption = true;
                        }
                    },
                    "response.output_audio_transcript.done" if !interrupted => {
                        if let Some(text) = m["transcript"].as_str() {
                            c.replace_live_caption(text)?;
                            reply_caption = true;
                            c.caption("Muse · ", text);
                        }
                    },
                    "error"|"session.closed"=>return Err(NETWORK),_=>{}
                }
            }
        };
        let mut job=std::pin::pin!(connect);
        let mut checked=Instant::now();
        while active() && started.elapsed()<Duration::from_secs(cfg.minutes*60){
            if checked.elapsed()>=Duration::from_secs(2) {
                if self.active_voice_secret()?.key!=secret.key {return Err(CANCEL);}
                checked=Instant::now();
            }
            c.seconds.store(connected.get().map_or(0, |t| t.elapsed().as_secs()),Ordering::Release);
            if let Ok(r)=tokio::time::timeout(Duration::from_millis(40),job.as_mut()).await{return r;}
            if started.elapsed()>Duration::from_secs(12)&&connected.get().is_none(){return Err(NETWORK);}
        }
        Ok(())
    });
        let result = c.end_session(result);
        // Round up to cover a partially elapsed billed second.
        let seconds = connected.get().map_or(0, |t| {
            let elapsed = t.elapsed();
            (elapsed.as_secs() + u64::from(elapsed.subsec_nanos() != 0)).min(cfg.minutes * 60)
        });
        reservation.settle(seconds)?;
        result
    }
}
#[cfg(test)]
#[test]
fn call_caps_silence_and_secret_isolation() {
    let cfg = CallSettings {
        minutes: 1,
        idle: 30,
        voice: "jade",
        language: "English",
        output: 0,
    };
    assert!(expired(60, 0, cfg) && expired(40, 30, cfg) && !expired(59, 29, cfg));
    let value: Value = serde_json::from_str(&hello(
        &VoiceSecret {
            hosted: false,
            key: Zeroizing::new("fixture".into()),
            keywords: vec![],
        },
        cfg,
    ))
    .unwrap();
    assert_eq!(value["session"]["audio"]["output"]["voice"], "jade");
    assert_eq!(value["authorization"]["access_token"], "fixture");
    let hosted = hello(&VoiceSecret {
        hosted: true, key: Zeroizing::new("test-token".into()), keywords: vec![],
    }, cfg);
    assert!(!hosted.contains("authorization") && !hosted.contains("test-token"));
    assert!(value["session"].get("delegation").is_none());
    let c = RealtimeCall::default();
    c.caption("You", "private");
    assert!(c.snapshot().1.is_empty());
    c.retain.store(true, Ordering::Release);
    for _ in 0..100 {
        c.caption("Test", &"a".repeat(2000));
    }
    assert!(c.snapshot().1.len() <= 24000);
}

#[cfg(test)]
#[test]
fn only_opted_in_speech_is_eligible_for_a_draft() {
    let call = RealtimeCall::default();
    call.caption("You · ", "private");
    assert!(call.last_request().is_none());
    call.retain.store(true, Ordering::Release);
    call.caption("You · ", "review the project");
    call.caption("Muse · ", "You · unrelated");
    assert_eq!(call.last_request().as_deref(), Some("review the project"));
    call.caption("You · ", &"x".repeat(16_001));
    assert!(call.last_request().is_none());
}

#[cfg(any(test, all(debug_assertions, feature = "private-window-tests")))]
include!("muse_voice_devices_test.rs");
#[cfg(test)]
include!("muse_provider_live_test.rs");
