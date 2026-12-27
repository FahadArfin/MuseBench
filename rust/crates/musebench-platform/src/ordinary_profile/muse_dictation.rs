use super::{OrdinaryProfile, OrdinarySourceRoots, work_transcription_http as api};
use crate::windows_speech::capture::voice_foreground;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{Win32::Media::Audio::*, core::PSTR};
use zeroize::Zeroizing;

const DEVICE: &str =
    "Couldn’t record. Check the default microphone and Windows microphone permissions.";
const DISCARD: &str = "Recording discarded. No audio was sent.";
const KEY: &str = "Check your separate API key in Settings › Voice.";
const RATE: u32 = 16_000;

fn wav(pcm: &[u8]) -> Zeroizing<Vec<u8>> { pcm_wav(pcm,RATE) }
pub(super) fn pcm_wav(pcm:&[u8],rate:u32) -> Zeroizing<Vec<u8>> {
    let len = pcm.len() as u32;
    let mut out = Zeroizing::new(Vec::with_capacity(44 + pcm.len()));
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(b"\x02\0\x10\0data");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

fn record(
    live: impl Fn() -> bool,
    finish: &AtomicBool,
    phase: &AtomicU8,
) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let mut pcm = Zeroizing::new(vec![0u8; RATE as usize * 2 * 60]);
    let mut header = Box::new(WAVEHDR {
        lpData: PSTR(pcm.as_mut_ptr()),
        dwBufferLength: pcm.len() as u32,
        ..Default::default()
    });
    let ptr = std::ptr::from_mut(&mut *header);
    let n = std::mem::size_of::<WAVEHDR>() as u32;
    let mut device = HWAVEIN::default();
    let format = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    if !live() {
        return Err(DISCARD);
    }
    // SAFETY: one worker owns the device. Header and samples stay at fixed
    // addresses, untouched until the driver has released the buffer.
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
        if waveInPrepareHeader(device, ptr, n) != 0 {
            waveInClose(device);
            return Err(DEVICE);
        }
        let started = waveInAddBuffer(device, ptr, n) == 0 && live() && waveInStart(device) == 0;
        if started {
            let start = Instant::now();
            phase.store(1, Ordering::Release);
            while live()
                && !finish.load(Ordering::Acquire)
                && start.elapsed() < Duration::from_secs(60)
            {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        let reset = waveInReset(device);
        let released = waveInUnprepareHeader(device, ptr, n);
        let closed = waveInClose(device);
        if released != 0 {
            // A defective driver may still be writing into these allocations.
            std::mem::forget(header);
            std::mem::forget(pcm);
            return Err(DEVICE);
        }
        if !started || reset != 0 || closed != 0 {
            return Err(DEVICE);
        }
    }
    if !live() {
        return Err(DISCARD);
    }
    let len = header.dwBytesRecorded as usize;
    if len < 3200 || len > pcm.len() || len % 2 != 0 {
        return Err("No usable audio. Try recording again.");
    }
    if !finish.load(Ordering::Acquire) {
        phase.store(2, Ordering::Release);
        let timeout = Instant::now() + Duration::from_secs(30);
        while live() && Instant::now() < timeout && !finish.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(35));
        }
    }
    if !live() || !finish.load(Ordering::Acquire) {
        return Err(DISCARD);
    }
    Ok(wav(&pcm[..len]))
}

impl OrdinaryProfile {
    pub fn dictate_with_muse(
        self: &Arc<Self>,
        hwnd: isize,
        cancel: &AtomicBool,
        finish: &AtomicBool,
        phase: &AtomicU8,
    ) -> Result<String, &'static str> {
        let live = || voice_foreground(hwnd, cancel);
        let roots = OrdinarySourceRoots::prepare(self.clone())
            .map_err(|_| "Couldn’t open the local profile.")?;
        let connection = self.active_voice_secret()?;
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| "Couldn’t start a recording session.")?;
        let id = format!("voice-{:032x}", u128::from_be_bytes(nonce));
        let audio = record(live, finish, phase)?;
        if !live() {
            return Err(DISCARD);
        }
        let seconds = ((audio.len().saturating_sub(44) as u64).div_ceil(u64::from(RATE) * 2)).max(1);
        let reservation = super::voice_budget::Reservation::for_voice(self, &connection, super::voice_budget::Kind::Dictation, seconds)?;
        phase.store(3, Ordering::Release);
        let submitted = api::submit_voice(&roots, self, &connection, &id, &audio, live);
        reservation.settle(seconds)?;
        let (_, turns) = submitted.map_err(|code| {
                match code {
                    "AUTH_UNAVAILABLE" | "AUTH_REJECTED" => KEY,
                    "RATE_LIMIT" => "Muse Voice is rate limited. Try again later.",
                    "REQUEST_NOT_SENT" | "INVALID_REQUEST" | "REFERENCE_REJECTED" => {
                        "Couldn’t send the recording. Check your connection and API key."
                    }
                    _ => {
                        "No transcript received. Meta may have used API credits. No retry was made."
                    }
                }
            })?;
        if !live() {
            return Err("Transcription canceled. API credits may have been used.");
        }
        let words = turns
            .iter()
            .filter_map(|t| t["text"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if words.is_empty() {
            return Err("No speech detected. Try speaking closer to the microphone.");
        }
        if words.len() > 32768 {
            return Err("Transcript too long. Try a shorter recording.");
        }
        Ok(words)
    }
}

#[cfg(test)]
#[test]
fn muse_dictation_encodes_mono_pcm() {
    let audio = wav(&vec![0; 32000]);
    assert_eq!(
        musebench_core::work::transcription::validate_wav(&audio),
        Ok(1.0)
    );
}

#[cfg(test)]
#[test]
fn canceled_dictation_never_opens_device() {
    let phase = AtomicU8::new(0);
    let result = record(|| false, &AtomicBool::new(false), &phase);
    assert_eq!(result.err(), Some(DISCARD));
    assert_eq!(phase.load(Ordering::Acquire), 0);
}
