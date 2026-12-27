use super::OrdinaryProfile;
use crate::windows_speech::capture::voice_foreground;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};
use windows::{
    Win32::Security::Credentials::*,
    core::{PCWSTR, PWSTR},
};
use zeroize::{Zeroize, Zeroizing};

type Result<T> = std::result::Result<T, &'static str>;
const KEY: &str = "Set a dedicated Meta API key in Settings › Voice.";
const STORE: &str = "Couldn’t access Windows Credential Manager.";
const NETWORK: &str =
    "Voice connection interrupted. No automatic retry. Audio already sent may be billed.";
const CANCEL: &str = "Stopped. Audio already streamed may be billed.";
const ENDPOINT: &str = "wss://api.meta.ai/v1/asr/realtime";
const CALL_ENDPOINT: &str = "wss://api.meta.ai/v1/voice/realtime";
const EVENT_BYTES: usize = 128 * 1024;
// A complete spoken turn is echoed as base64 in conversation.item.added
// and .done before the first reply. Bound it by our longest supported call.
const MAX_CALL_MINUTES: usize = 10;
fn voice_socket_config(endpoint: &str) -> WebSocketConfig {
    let limit = if endpoint == CALL_ENDPOINT {
        MAX_CALL_MINUTES * 60 * 48_000 / 3 * 4 + EVENT_BYTES
    } else {
        EVENT_BYTES
    };
    WebSocketConfig::default()
        .max_message_size(Some(limit))
        .max_frame_size(Some(limit))
}
const MODEL: &str = "muse-voice-transcribe-1.0";
mod hosted { include!("muse_hosted.rs"); }
pub use hosted::HostedVoiceLogin;

pub(super) struct VoiceSecret {
    pub(super) hosted: bool,
    pub(super) key: Zeroizing<String>,
    keywords: Vec<String>,
}

fn terms(raw: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    for term in raw
        .split([',', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if term.chars().any(char::is_control) || term.chars().count() > 48 || words.len() >= 30 {
            return Err("Use up to 30 terms of 48 characters each.");
        }
        if !words.iter().any(|w| w == term) {
            words.push(term.to_owned());
        }
    }
    Ok(words)
}
fn valid(key: &str) -> bool {
    !key.starts_with("mbv_") && (10..=2048).contains(&key.len()) && key.bytes().all(|c| c.is_ascii_graphic())
}
impl OrdinaryProfile {
    fn voice_slot(&self) -> Result<Vec<u16>> {
        let id = self.hosting_fence_identity().map_err(|_| STORE)?;
        Ok(
            format!("MuseBench/Voice/v1/{:032x}\0", u128::from_le_bytes(id))
                .encode_utf16()
                .collect(),
        )
    }
    pub fn voice_keywords(&self) -> Result<String> {
        Ok(self.voice_secret()?.keywords.join(", "))
    }
    pub(super) fn voice_secret(&self) -> Result<VoiceSecret> {
        let bytes = Self::read_credential(&self.voice_slot()?)?;
        Self::parse_voice_key(&bytes)
    }
    fn read_credential(name: &[u16]) -> Result<Zeroizing<Vec<u8>>> {
        let mut raw = std::ptr::null_mut();
        // CredRead owns this allocation until CredFree. Copy only the bounded
        // blob and erase the temporary OS copy before returning.
        let bytes = unsafe {
            CredReadW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None, &mut raw).map_err(|e| {
                use windows::{core::HRESULT, Win32::Foundation::ERROR_NOT_FOUND};
                if e.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0) { KEY } else { STORE }
            })?;
            let c = &*raw;
            let len = c.CredentialBlobSize as usize;
            let data = if (1..=2560).contains(&len) && !c.CredentialBlob.is_null() {
                let b = std::slice::from_raw_parts_mut(c.CredentialBlob, len);
                let out = Zeroizing::new(b.to_vec());
                b.zeroize();
                Some(out)
            } else {
                None
            };
            CredFree(raw.cast());
            data.ok_or(STORE)?
        };
        Ok(bytes)
    }
    fn parse_voice_key(bytes: &[u8]) -> Result<VoiceSecret> {
        let (key, hints) = std::str::from_utf8(bytes)
            .map_err(|_| KEY)?
            .split_once('\n')
            .ok_or(KEY)?;
        if !valid(key) {
            return Err(KEY);
        }
        Ok(VoiceSecret {
            hosted: false,
            key: Zeroizing::new(key.to_owned()),
            keywords: terms(hints)?,
        })
    }
    pub fn save_voice_key(&self, input: &str, hints: &str) -> Result<()> {
        let key = if input.trim().is_empty() {
            self.voice_secret()?.key
        } else {
            Zeroizing::new(input.trim().to_owned())
        };
        if !valid(&key) {
            return Err("Enter a valid Meta API key.");
        }
        let mut bytes =
            Zeroizing::new(format!("{}\n{}", key.as_str(), terms(hints)?.join(", ")).into_bytes());
        if bytes.len() > 2560 {
            return Err("Shorten your vocabulary list.");
        }
        Self::write_credential(self.voice_slot()?, &mut bytes)
    }
    fn write_credential(mut name: Vec<u16>, bytes: &mut [u8]) -> Result<()> {
        let mut user = "Muse Voice\0".encode_utf16().collect::<Vec<_>>();
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlobSize: bytes.len() as u32,
            CredentialBlob: bytes.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // CredWrite copies the input synchronously. Pointers outlive the call.
        unsafe { CredWriteW(&c, 0) }.map_err(|_| STORE)
    }
    pub fn remove_voice_key(&self) -> Result<()> {
        let name = self.voice_slot()?;
        unsafe { CredDeleteW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None) }.map_err(|_| STORE)
    }
}

#[derive(Default, Clone)]
pub struct VoiceFrame {
    pub words: String,
    pub levels: [u8; 28],
    pub waveform: [[u8; 4]; 28],
    pub frames: u32,
    pub listening: bool,
}
#[derive(Default)]
pub struct LiveVoice {
    pub cancel: AtomicBool,
    pub paused: AtomicBool,
    pub finish: AtomicBool,
    frame: Mutex<VoiceFrame>,
    #[cfg(any(test, all(debug_assertions, feature = "private-window-tests")))]
    recording_final: AtomicBool,
}
impl LiveVoice {
    pub fn snapshot(&self) -> VoiceFrame {
        self.frame.lock().map(|f| f.clone()).unwrap_or_default()
    }
}

// Display only amplitude. Neither the meter nor the UI holds PCM buffers.
fn push_voice_level(pcm: &[u8], history: &mut [[u8; 4]; 28]) -> f64 {
    // Preserve 20 ms of detail per bar without retaining speech. The
    // silence detector still sees the RMS of the entire 80 ms frame.
    let samples = pcm.len() / 2;
    if samples == 0 { return 0.; }
    let mut energy = [0.; 4];
    let mut counts = [0u32; 4];
    for (i, sample) in pcm.chunks_exact(2).enumerate() {
        let band = i * 4 / samples;
        energy[band] += f64::from(i16::from_le_bytes([sample[0], sample[1]])).powi(2);
        counts[band] += 1;
    }
    history.rotate_left(1);
    history[27] = std::array::from_fn(|i| {
        let rms = (energy[i] / counts[i].max(1) as f64).sqrt();
        (rms.sqrt() * 1.4).min(100.) as u8
    });
    (energy.iter().sum::<f64>() / samples as f64).sqrt()
}

#[derive(Default)]
struct Speech {
    done: String,
    partial: String,
    heard: bool,
    quiet: u32,
}
impl Speech {
    fn update(&mut self, event: &Value) -> Result<String> {
        if event["type"] == "error" {
            return Err("Meta declined the voice stream. Check your voice key and API credits.");
        }
        if event["type"] == "transcript" {
            let text = event["transcript"]
                .as_str()
                .filter(|s| !s.contains('\0'))
                .ok_or(NETWORK)?
                .trim();
            if text.len() + self.done.len() > 16000 {
                return Err("Transcript too long. Try shorter phrases.");
            }
            self.partial = text.into();
            if event["final"] == true && !text.is_empty() {
                if !self.done.is_empty() {
                    self.done.push(' ');
                }
                self.done.push_str(text);
                self.partial.clear();
            }
        }
        Ok(format!("{} {}", self.done, self.partial).trim().to_owned())
    }
    fn meter(&mut self, pcm: &[u8], frame: &mut VoiceFrame) -> bool {
        let rms = push_voice_level(pcm, &mut frame.waveform);
        frame.levels.rotate_left(1);
        frame.levels[27] = (rms.sqrt() * 1.4).min(100.) as u8;
        frame.frames += 1;
        if rms > 380. {
            self.heard = true;
            self.quiet = 0;
        } else if self.heard {
            self.quiet += 1;
        }
        self.quiet >= 38 || frame.frames >= 7500 || (!self.heard && frame.frames >= 250)
    }
}

mod capture {
    use super::{Result, Zeroizing};
    use std::{cell::UnsafeCell, collections::VecDeque, mem::size_of};
    use windows::{Win32::Media::Audio::*, core::PSTR};
    const DEVICE: &str = "Check the default microphone and Windows audio permissions.";
    const SIZE: u32 = size_of::<WAVEHDR>() as u32;
    struct Buffer {
        header: Box<UnsafeCell<WAVEHDR>>,
        bytes: Zeroizing<Vec<u8>>,
    }
    pub(super) struct Mic {
        device: HWAVEIN,
        buffers: VecDeque<Buffer>,
    }
    impl Mic {
        pub(super) fn open() -> Result<Self> {
            let format = WAVEFORMATEX {
                wFormatTag: 1,
                nChannels: 1,
                nSamplesPerSec: 24000,
                nAvgBytesPerSec: 48000,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let mut device = HWAVEIN::default();
            // The worker owns the device and uses no callbacks. Keep four 80 ms
            // buffers ready so WebSocket processing never reads a live buffer.
            unsafe {
                if waveInOpen(
                    Some(&mut device),
                    WAVE_MAPPER,
                    &format,
                    None,
                    None,
                    CALLBACK_NULL,
                ) != 0
                {
                    return Err(DEVICE);
                }
            }
            let mut mic = Self {
                device,
                buffers: VecDeque::with_capacity(4),
            };
            for _ in 0..4 {
                let mut bytes = Zeroizing::new(vec![0u8; 3840]);
                let header = Box::new(UnsafeCell::new(WAVEHDR {
                    lpData: PSTR(bytes.as_mut_ptr()),
                    dwBufferLength: 3840,
                    ..Default::default()
                }));
                mic.queue(Buffer { header, bytes })?;
            }
            if unsafe { waveInStart(device) } != 0 {
                return Err(DEVICE);
            }
            Ok(mic)
        }
        fn queue(&mut self, b: Buffer) -> Result<()> {
            let ptr = b.header.get();
            // Both heap allocations are stable until successful unprepare.
            if unsafe { waveInPrepareHeader(self.device, ptr, SIZE) } != 0 {
                return Err(DEVICE);
            }
            self.buffers.push_back(b);
            if unsafe { waveInAddBuffer(self.device, ptr, SIZE) } != 0 {
                return Err(DEVICE);
            }
            Ok(())
        }
        // Reset returns queued buffers, including the last, partly filled one.
        // Discard and pause use Drop instead and never transmit the tail.
        pub(super) fn drain(mut self) -> Result<Vec<u8>> {
            if unsafe { waveInReset(self.device) } != 0 {
                return Err(DEVICE);
            }
            let mut tail = Vec::new();
            while let Some(b) = self.buffers.front() {
                let ptr = b.header.get();
                if unsafe { waveInUnprepareHeader(self.device, ptr, SIZE) } != 0 {
                    return Err(DEVICE);
                }
                let len = unsafe { (*ptr).dwBytesRecorded } as usize;
                tail.extend_from_slice(b.bytes.get(..len).ok_or(DEVICE)?);
                self.buffers.pop_front();
            }
            Ok(tail)
        }
        pub(super) fn next(&mut self) -> Result<Option<Vec<u8>>> {
            let ptr = self.buffers.front().ok_or(DEVICE)?.header.get();
            match unsafe { waveInUnprepareHeader(self.device, ptr, SIZE) } {
                WAVERR_STILLPLAYING => return Ok(None),
                0 => {}
                _ => return Err(DEVICE),
            }
            let b = self.buffers.pop_front().ok_or(DEVICE)?;
            // The driver has returned ownership.
            let header = unsafe { &mut *ptr };
            let len = header.dwBytesRecorded as usize;
            if len != b.bytes.len() {
                return Err(DEVICE);
            }
            let pcm = b.bytes.to_vec();
            header.dwBytesRecorded = 0;
            header.dwFlags = 0;
            self.queue(b)?;
            Ok(Some(pcm))
        }
    }
    impl Drop for Mic {
        fn drop(&mut self) {
            unsafe {
                waveInReset(self.device);
                for b in self.buffers.drain(..) {
                    // Never free memory that a failing driver could still write.
                    if waveInUnprepareHeader(self.device, b.header.get(), SIZE) != 0 {
                        std::mem::forget(b);
                    }
                }
                waveInClose(self.device);
            }
        }
    }
}

// Keep device ownership at the boundary. Both live paths take the same
// 24 kHz mono PCM16 blocks, including a partial final block on Stop.
trait VoiceInput: Sized {
    fn next(&mut self) -> Result<Option<Vec<u8>>>;
    fn drain(self) -> Result<Vec<u8>>;
}

impl VoiceInput for capture::Mic {
    fn next(&mut self) -> Result<Option<Vec<u8>>> {
        capture::Mic::next(self)
    }
    fn drain(self) -> Result<Vec<u8>> {
        capture::Mic::drain(self)
    }
}

fn handshake(secret: &VoiceSecret) -> String {
    let mut hello = json!({"audioEncoding":"PCM_24KHZ","model":MODEL,"mode":"PUSH_TO_TALK","partialMode":"CUMULATIVE","emitAudioProgress":false});
    if !secret.keywords.is_empty() {
        hello["keywords"] = json!(secret.keywords);
    }
    if !secret.hosted {
        hello["authorization"] = json!({"accessToken":format!("Bearer {}",secret.key.as_str())});
    }
    hello.to_string()
}

impl OrdinaryProfile {
    pub fn stream_voice(self:&std::sync::Arc<Self>, hwnd: isize, control: &LiveVoice) -> Result<String> {
        self.stream_voice_from(control, || voice_foreground(hwnd, &control.cancel), capture::Mic::open)
    }

    fn stream_voice_from<M: VoiceInput>(
        self: &std::sync::Arc<Self>,
        control: &LiveVoice,
        active: impl Fn() -> bool,
        open_mic: impl Fn() -> Result<M>,
    ) -> Result<String> {
        if !active() {
            return Err(CANCEL);
        }
        let secret = self.active_voice_secret()?;
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err(NETWORK);
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| NETWORK)?;
        let reservation = super::voice_budget::Reservation::for_voice(self, &secret, super::voice_budget::Kind::Dictation, 601)?;
        let mut submitted_bytes = 0u64;
        let mut clip = Zeroizing::new(Vec::new());
        let result = rt.block_on(async {
            let mut work = std::pin::pin!(self.voice_socket(&secret, control, &active, &mut submitted_bytes, &mut clip, open_mic));
            let start = Instant::now();
            while active() && start.elapsed() < Duration::from_secs(630) {
                if let Ok(result) =
                    tokio::time::timeout(Duration::from_millis(40), work.as_mut()).await
                {
                    return result;
                }
            }
            Err(CANCEL)
        });
        // Mono 24 kHz PCM16. Count attempted sends, including an actual tail,
        // as a dropped connection can leave delivery uncertain.
        let seconds = submitted_bytes.div_ceil(48_000);
        reservation.settle(seconds)?;
        drop(rt);
        // One contiguous clip avoids split words at chunk boundaries. Replace
        // the preview, never append a second copy of the same utterance.
        if !active() {return Err(CANCEL);}
        if clip.is_empty() || !control.finish.load(Ordering::Acquire) || self.active_voice_secret()?.key!=secret.key {return result;}
        let roots=super::OrdinarySourceRoots::prepare(self.clone()).map_err(|_| STORE)?;
        let Ok(batch)=super::voice_budget::Reservation::for_voice(self,&secret,super::voice_budget::Kind::Dictation,seconds) else {return result};
        let mut nonce=[0u8;16];
        getrandom::fill(&mut nonce).map_err(|_| STORE)?;
        let wav=super::muse_dictation::pcm_wav(&clip,24_000);
        let response=super::work_transcription_http::submit_voice(&roots,self,&secret,&format!("voice-{:032x}",u128::from_be_bytes(nonce)),&wav,&active);
        batch.settle(seconds)?;
        if !active(){return Err(CANCEL);}
        if let Ok((_,turns))=response {
            let words=turns.iter().filter_map(|t|t["text"].as_str()).map(str::trim).filter(|t|!t.is_empty()).collect::<Vec<_>>().join(" ");
            if !words.is_empty() {
                #[cfg(any(test, all(debug_assertions, feature = "private-window-tests")))]
                control.recording_final.store(true, Ordering::Release);
                return Ok(words);
            }
        }
        result
    }
    async fn voice_socket<M: VoiceInput>(
        &self,
        secret: &VoiceSecret,
        control: &LiveVoice,
        active: &dyn Fn() -> bool,
        submitted_bytes: &mut u64,
        clip: &mut Vec<u8>,
        open_mic: impl Fn() -> Result<M>,
    ) -> Result<String> {
        use tokio::time::timeout;
        let mut socket = timeout(Duration::from_secs(12), async {
            let mut ws=voice_transport(ENDPOINT, secret).await?;
            if !active()
                || control.finish.load(Ordering::Acquire)
                || self.active_voice_secret()?.key != secret.key
            {
                return Err(CANCEL);
            }
            ws.send(Message::text(handshake(secret)))
                .await
                .map_err(|_| NETWORK)?;
            let Some(Ok(Message::Text(reply))) = ws.next().await else {
                return Err(NETWORK);
            };
            let ack: Value = serde_json::from_str(&reply).map_err(|_| NETWORK)?;
            if ack["sessionId"].as_str().is_none_or(str::is_empty) || ack["type"] == "error" {
                return Err("Check the voice API key and available credits.");
            }
            Ok(ws)
        })
        .await
        .map_err(|_| NETWORK)??;
        let mut speech = Speech::default();
        let mut mic = None;
        let mut ending: Option<Instant> = None;
        let mut last_check = Instant::now();
        loop {
            if !active() {
                return Err(CANCEL);
            }
            if last_check.elapsed() > Duration::from_secs(2) {
                if self.active_voice_secret()?.key != secret.key {
                    return Err(CANCEL);
                }
                last_check = Instant::now();
            }
            if ending.is_none() {
                let mut finish = control.finish.load(Ordering::Acquire);
                if control.paused.load(Ordering::Acquire) {
                    mic = None;
                    speech.quiet = 0;
                } else if !finish {
                    if mic.is_none() {
                        mic = Some(open_mic()?);
                        control.frame.lock().map_err(|_| NETWORK)?.listening = true;
                    }
                    if let Some(pcm) = mic.as_mut().ok_or(NETWORK)?.next()? {
                        if !active() {
                            return Err(CANCEL);
                        }
                        if control.paused.load(Ordering::Acquire) {
                            continue;
                        }
                        finish =
                            speech.meter(&pcm, &mut *control.frame.lock().map_err(|_| NETWORK)?);
                        clip.extend_from_slice(&pcm);
                        *submitted_bytes += pcm.len() as u64;
                        timeout(Duration::from_secs(2), socket.send(Message::binary(pcm)))
                            .await
                            .map_err(|_| NETWORK)?
                            .map_err(|_| NETWORK)?;
                    }
                }
                if finish {
                    if let Some(device) = mic.take() {
                        let tail = device.drain()?;
                        if !active() {
                            return Err(CANCEL);
                        }
                        if !tail.is_empty() && !control.paused.load(Ordering::Acquire) {
                            clip.extend_from_slice(&tail);
                        *submitted_bytes += tail.len() as u64;
                        timeout(Duration::from_secs(2), socket.send(Message::binary(tail)))
                                .await
                                .map_err(|_| NETWORK)?
                                .map_err(|_| NETWORK)?;
                        }
                    }
                    control.finish.store(true, Ordering::Release);
                    timeout(
                        Duration::from_secs(2),
                        socket.send(Message::text(r#"{"type":"endStream"}"#)),
                    )
                    .await
                    .map_err(|_| NETWORK)?
                    .map_err(|_| NETWORK)?;
                    ending = Some(Instant::now());
                }
            }
            if ending.is_some_and(|t| t.elapsed() > Duration::from_secs(10)) {
                return Err(NETWORK);
            }
            match timeout(Duration::from_millis(14), socket.next()).await {
                Ok(Some(Ok(Message::Text(text)))) => {
                    let event: Value = serde_json::from_str(&text).map_err(|_| NETWORK)?;
                    let words = speech.update(&event)?;
                    control.frame.lock().map_err(|_| NETWORK)?.words = words;
                }
                Ok(Some(Ok(Message::Close(Some(close))))) if ending.is_some()
                    && close.code == tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Normal => break,
                Ok(Some(Err(_))) | Ok(Some(Ok(Message::Close(_)))) | Ok(None) => {
                    return Err(NETWORK);
                }
                _ => {}
            }
        }
        if speech.done.is_empty() {
            Err("No final speech detected. Try again closer to the microphone.")
        } else {
            Ok(speech.done)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_partials_replace_and_finals_accumulate() {
        let mut speech = Speech::default();
        for (text, last, want) in [
            ("hel", false, "hel"),
            ("hello", true, "hello"),
            ("M", false, "hello M"),
            ("Muse", true, "hello Muse"),
        ] {
            assert_eq!(
                speech
                    .update(&json!({"type":"transcript","transcript":text,"final":last}))
                    .unwrap(),
                want
            );
        }
        assert_eq!(speech.done, "hello Muse");
        assert!(
            speech
                .update(&json!({"type":"error","message":"private"}))
                .unwrap_err()
                .find("private")
                .is_none()
        );
        assert!(
            speech
                .update(&json!({"type":"transcript","transcript":"x".repeat(16001)}))
                .is_err()
        );
    }
    #[test]
    fn synthetic_pcm_meter_and_silence() {
        let mut s = Speech::default();
        let mut frame = VoiceFrame::default();
        for _ in 0..249 {
            assert!(!s.meter(&[0; 3840], &mut frame));
        }
        assert!(s.meter(&[0; 3840], &mut frame));
        let mut frame = VoiceFrame::default();
        assert!(!s.meter(&[12; 3840], &mut frame));
        assert!(frame.levels[27] > 0);
        for _ in 0..37 {
            assert!(!s.meter(&[0; 3840], &mut frame));
        }
        assert!(s.meter(&[0; 3840], &mut frame));
    }
    #[test]
    fn live_uses_explicit_voice_secret_and_bounded_vocabulary() {
        let secret = VoiceSecret {
            hosted: false,
            key: Zeroizing::new("fixture-voice-only".into()),
            keywords: terms("Muse, GPUI, Muse\nRust").unwrap(),
        };
        let msg: Value = serde_json::from_str(&handshake(&secret)).unwrap();
        assert_eq!(
            msg["authorization"]["accessToken"],
            "Bearer fixture-voice-only"
        );
        assert_eq!(msg["keywords"], json!(["Muse", "GPUI", "Rust"]));
        assert_eq!(msg["audioEncoding"], "PCM_24KHZ");
        assert!(!valid("abc\nxyz12345"));
        assert!(terms(&"t".repeat(49)).is_err());
        assert!(
            terms(
                &(1..=31)
                    .map(|i| i.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            )
            .is_err()
        );
    }
}

async fn voice_transport(
    endpoint: &str,
    secret: &VoiceSecret,
) -> Result<tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>> {
    use musebench_public_web::{discovery_destination, discovery_tls};
    use tokio_tungstenite::tungstenite::Error;
    let host = secret.voice_host()?;
    let request = hosted::socket_request(host, endpoint, secret)?;
    let url = url::Url::parse(&format!("https://{host}/")).map_err(|_| NETWORK)?;
    let addr = std::net::SocketAddr::new(
        discovery_destination(&url).await.map_err(|_| NETWORK)?,
        443,
    );
    let tcp = tokio::net::TcpStream::connect(addr).await.map_err(|_| NETWORK)?;
    if tcp.peer_addr().ok() != Some(addr) {
        return Err(NETWORK);
    }
    let tls = tokio_rustls::TlsConnector::from(discovery_tls().map_err(|_| NETWORK)?)
        .connect(
            rustls::pki_types::ServerName::try_from(host).map_err(|_| NETWORK)?,
            tcp,
        )
        .await
        .map_err(|_| NETWORK)?;
    let config = voice_socket_config(endpoint);
    let (ws, _) = tokio_tungstenite::client_async_with_config(request, tls, Some(config))
        .await
        .map_err(|err| match err {
            Error::Http(reply) if secret.hosted => match reply.status().as_u16() {
                401 | 403 => "Voice session rejected. Disconnect and sign in to Voice again.",
                429 => "Voice limit reached. Please try again later.",
                _ => NETWORK,
            },
            _ => NETWORK,
        })?;
    Ok(ws)
}
mod conversation { include!("muse_conversation.rs"); }
pub use conversation::{CallSettings,RealtimeCall,headset_outputs,headset_test};
