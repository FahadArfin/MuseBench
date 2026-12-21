//! Short, bounded, in-memory PCM cues. Amplitude only affects this sound.
use std::sync::atomic::{AtomicBool, Ordering};
use windows::{
    Win32::Media::Audio::{
        PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_NOSTOP, SND_SYNC, SND_SYSTEM,
    },
    core::PCWSTR,
};

static PLAYING: AtomicBool = AtomicBool::new(false);

fn wave(tone: &str, volume: u8, custom: &[u8]) -> Option<Vec<u8>> {
    if volume == 0 || volume > 100 {
        return None;
    }
    let notes: &[(f32, f32)] = match tone {
        "custom" if !custom.is_empty() && custom.len() <= 144000 && custom.len() % 2 == 0 => &[],
        "bell" => &[(0., 784.), (0., 1174.66)],
        "ripple" => &[(0., 659.25), (0.105, 987.77)],
        "pulse" => &[(0., 523.25), (0.085, 523.25)],
        _ => return None,
    };
    let gain = f32::from(volume) / 100.;
    const RATE: u32 = 24000;
    let samples = if tone == "custom" {
        custom.len() as u32 / 2
    } else {
        RATE * 2 / 5
    };
    let mut wav = Vec::with_capacity(44 + samples as usize * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&[1, 0, 1, 0]);
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&[2, 0, 16, 0]);
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 2).to_le_bytes());
    if tone == "custom" {
        for bytes in custom.chunks_exact(2) {
            let sample = i16::from_le_bytes([bytes[0], bytes[1]]);
            wav.extend_from_slice(&((f32::from(sample) * gain) as i16).to_le_bytes());
        }
        return Some(wav);
    }
    for i in 0..samples {
        let t = i as f32 / RATE as f32;
        let sample: f32 = notes
            .iter()
            .map(|&(start, hz)| {
                let age = (t - start).max(0.);
                let envelope = (age * 170.).min(1.) * (-13. * age).exp();
                (std::f32::consts::TAU * hz * age).sin() * envelope
            })
            .sum();
        let fade = ((samples - 1 - i) as f32 / 240.).min(1.);
        let value = (sample * gain * 0.42 * fade * i16::MAX as f32) as i16;
        wav.extend_from_slice(&value.to_le_bytes());
    }
    Some(wav)
}

pub fn play_tone(prefs: &crate::ordinary_profile::OrdinaryAppearance) {
    let tone = prefs.notification_tone.as_str();
    if tone == "system"
        || !crate::ordinary_tray::on_interactive_desktop()
        || PLAYING.swap(true, Ordering::AcqRel)
    {
        return;
    }
    let Some(bytes) = wave(tone, prefs.alert_volume(), &prefs.notification_pcm) else {
        PLAYING.store(false, Ordering::Release);
        return;
    };
    if std::thread::Builder::new()
        .name("notification-tone".into())
        .spawn(move || {
            // SND_MEMORY accepts a RIFF byte buffer. SND_SYNC keeps the playback
            // lifetime inside this call, while the worker still owns the buffer.
            unsafe {
                let _ = PlaySoundW(
                    PCWSTR(bytes.as_ptr().cast()),
                    None,
                    SND_MEMORY | SND_SYNC | SND_NOSTOP | SND_NODEFAULT | SND_SYSTEM,
                );
            }
            PLAYING.store(false, Ordering::Release);
        })
        .is_err()
    {
        PLAYING.store(false, Ordering::Release);
    }
}

#[test]
fn cue_levels_are_bounded_and_distinct() {
    for tone in ["bell", "ripple", "pulse"] {
        let mut prior = 0;
        for level in [19, 52, 100] {
            let bytes = wave(tone, level, &[]).unwrap();
            assert_eq!(bytes.len(), 19244);
            assert_eq!(&bytes[0..4], b"RIFF");
            assert_eq!(&bytes[36..40], b"data");
            assert_eq!(&bytes[bytes.len() - 2..], &[0, 0]);
            let peak = bytes[44..]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
                .max()
                .unwrap();
            assert!(peak > prior && peak < 28000);
            prior = peak;
        }
    }
    assert!(wave("system", 52, &[]).is_none());
    assert!(wave("bell", 0, &[]).is_none());
}

#[test]
fn custom_cues_scale_signed_samples_and_mute() {
    let pcm = [0x00, 0x80, 0x00, 0x40];
    assert_eq!(&wave("custom", 50, &pcm).unwrap()[44..], &[0, 0xc0, 0, 0x20]);
    assert_eq!(&wave("custom", 100, &pcm).unwrap()[44..], &pcm);
    assert!(wave("custom", 0, &pcm).is_none());
    assert!(wave("custom", 50, &[1]).is_none());
}
