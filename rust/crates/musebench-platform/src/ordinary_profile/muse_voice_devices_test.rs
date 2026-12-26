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
    audible_until: Option<Instant>,
    interruptions: usize,
}
impl VoicePlayback for &std::cell::RefCell<CollectedAudio> {
    fn playing(&mut self) -> Result<bool> {
        Ok(self
            .borrow()
            .audible_until
            .is_some_and(|until| until > Instant::now()))
    }
    fn play(&mut self, bytes: Vec<u8>) -> Result<()> {
        let mut audio = self.borrow_mut();
        if bytes.is_empty() || bytes.len() % 2 != 0 || audio.data.len() + bytes.len() > 480000 {
            return Err(DEVICE);
        }
        let now = Instant::now();
        let queued = audio.audible_until.unwrap_or(now).max(now);
        audio.audible_until = Some(queued + Duration::from_secs_f64(bytes.len() as f64 / 48000.));
        audio.data.extend(bytes);
        audio.last = Some(now);
        audio.packets += 1;
        Ok(())
    }
    fn flush(&mut self) -> Result<()> {
        // The next speech start cancels queued output. It must also disarm
        // the test hang-up timer for that interrupted response.
        let mut audio = self.borrow_mut();
        audio.interruptions += usize::from(audio.last.take().is_some());
        audio.audible_until = None;
        audio.data.clear();
        Ok(())
    }
}

// The private Windows test starts the normal composer workers. Supply only
// the two audio devices so the probe never records or plays ambient audio.
#[cfg(all(debug_assertions, feature = "private-window-tests"))]
impl OrdinaryProfile {
    #[doc(hidden)]
    pub fn private_dictate_wav(
        self: &std::sync::Arc<Self>,
        control: &LiveVoice,
        wav: &[u8],
    ) -> Result<String> {
        let pcm = live_test_clip(wav);
        let started = Instant::now();
        let words = self.stream_voice_from(
            control,
            || {
                !control.cancel.load(Ordering::Acquire)
                    && started.elapsed() < Duration::from_secs(28)
            },
            || {
                Ok(PacedPcm {
                    pcm,
                    next: Instant::now() + Duration::from_millis(80),
                })
            },
        )?;
        if !control.recording_final.load(Ordering::Acquire) {
            return Err("Test draft did not use the recording service.");
        }
        Ok(words)
    }

    #[doc(hidden)]
    pub fn private_call_wav(
        &self,
        cfg: CallSettings,
        control: &RealtimeCall,
        wav: &[u8],
    ) -> Result<()> {
        if control.agent.load(Ordering::Acquire) {
            return Err(CANCEL);
        }
        let pcm = live_test_clip(wav);
        let sink = std::cell::RefCell::new(CollectedAudio::default());
        let started = Instant::now();
        self.call_with_devices(
            cfg,
            control,
            || {
                if started.elapsed() > Duration::from_secs_f64(pcm.len() as f64 / 48000. + 1.)
                    && !sink
                        .borrow()
                        .audible_until
                        .is_some_and(|until| until + Duration::from_millis(900) > Instant::now())
                    && sink
                        .borrow()
                        .last
                        .is_some_and(|last| last.elapsed() > Duration::from_millis(1600))
                {
                    control.cancel.store(true, Ordering::Release);
                }
                started.elapsed() < Duration::from_secs(28)
                    && !control.cancel.load(Ordering::Acquire)
            },
            || {
                Ok(PacedPcm {
                    pcm,
                    next: Instant::now() + Duration::from_millis(80),
                })
            },
            |_| Ok(&sink),
        )?;
        let audio = sink.into_inner();
        eprintln!(
            "private voice playback: {} packets, {} bytes, {} interruptions",
            audio.packets,
            audio.data.len(),
            audio.interruptions
        );
        if audio.data.len() < 4000
            || !audio
                .data
                .chunks_exact(2)
                .any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 500)
        {
            return Err("Test call returned no audible signal.");
        }
        if std::env::var("MB_TEST_FEATURES").as_deref() == Ok("live-composer") {
            use std::io::Write as _;
            std::fs::File::create_new("voice-reply.wav")
                .and_then(|mut f| {
                    f.write_all(&super::super::muse_dictation::pcm_wav(&audio.data, 24_000))
                })
                .map_err(|_| DEVICE)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn interrupted_speaker_disarms_idle_probe_and_resets_meter() {
    let sink = std::cell::RefCell::new(CollectedAudio::default());
    let mut output = &sink;
    let call = RealtimeCall::default();
    let pcm = vec![0x20; 3840];
    call.meter(&pcm);
    assert!(call.levels()[27] > 0);
    let mut burst = vec![0; 3840];
    burst[960..1920].fill(0x30);
    call.meter(&burst);
    let [a, b, c, d] = call.waveform()[27];
    assert!(a == 0 && b > 50 && c == 0 && d == 0);
    assert!(call.waveform()[26].iter().all(|n| *n > 0));
    call.muted.store(true, Ordering::Release);
    assert_eq!(call.levels(), [0; 28]);
    output.play(pcm).unwrap();
    assert!(sink.borrow().last.is_some());
    output.flush().unwrap();
    assert!(sink.borrow().last.is_none());
    assert!(!output.playing().unwrap());
    assert_eq!(sink.borrow().interruptions, 1);
    call.muted.store(false, Ordering::Release);
    call.end_session(Ok(())).unwrap();
    assert_eq!(call.levels(), [0; 28]);
}
