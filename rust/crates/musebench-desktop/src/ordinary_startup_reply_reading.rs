use std::{
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Foundation::TypedEventHandler,
    Media::{
        Core::MediaSource,
        Playback::MediaPlayer,
        SpeechSynthesis::{SpeechSynthesisStream, SpeechSynthesizer},
    },
    Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream},
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

const UNAVAILABLE: &str = "An installed Windows reading voice is unavailable.";
const FAILED: &str = "Windows could not read this response.";
struct Apartment;
impl Apartment {
    fn open() -> Result<Self, &'static str> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| UNAVAILABLE)?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
struct Player(MediaPlayer);
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}
struct Voice(SpeechSynthesizer);
impl Drop for Voice {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

fn synthesize(
    voice: &Voice,
    text: &str,
    cancel: &AtomicBool,
) -> Result<Option<SpeechSynthesisStream>, &'static str> {
    let operation = voice
        .0
        .SynthesizeTextToStreamAsync(&HSTRING::from(text))
        .map_err(|_| FAILED)?;
    let started = Instant::now();
    while operation.Status().map_err(|_| FAILED)?.0 == 0 {
        if cancel.load(Ordering::Acquire) || started.elapsed() > Duration::from_secs(12) {
            let _ = operation.Cancel();
            return if cancel.load(Ordering::Acquire) {
                Ok(None)
            } else {
                Err(FAILED)
            };
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    operation.GetResults().map(Some).map_err(|_| FAILED)
}

fn play(stream: &SpeechSynthesisStream, cancel: &AtomicBool) -> Result<(), &'static str> {
    let source = MediaSource::CreateFromStream(stream, &stream.ContentType().map_err(|_| FAILED)?)
        .map_err(|_| FAILED)?;
    play_source(&source, cancel)
}

fn play_source(source: &MediaSource, cancel: &AtomicBool) -> Result<(), &'static str> {
    let player = Player(MediaPlayer::new().map_err(|_| FAILED)?);
    let state = Arc::new(AtomicU8::new(0));
    let end = state.clone();
    let fail = state.clone();
    let _end = player
        .0
        .MediaEnded(&TypedEventHandler::new(move |_, _| {
            end.store(1, Ordering::Release);
            Ok(())
        }))
        .map_err(|_| FAILED)?;
    let _failed = player
        .0
        .MediaFailed(&TypedEventHandler::new(move |_, _| {
            fail.store(2, Ordering::Release);
            Ok(())
        }))
        .map_err(|_| FAILED)?;
    player.0.SetSource(source).map_err(|_| FAILED)?;
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    player.0.Play().map_err(|_| FAILED)?;
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        match state.load(Ordering::Acquire) {
            1 => return Ok(()),
            2 => return Err(FAILED),
            _ => {}
        }
        if started.elapsed() > Duration::from_secs(450) {
            return Err(FAILED);
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

const NARRATION_LIMIT: usize = 16 * 1024 * 1024;
const NARRATION_CANCELLED: &str = "Narration was cancelled.";
const NARRATION_INVALID: &str = "Enter a plain narration script of up to 1,500 characters.";

struct SpeechStream(SpeechSynthesisStream);
impl Drop for SpeechStream {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}
struct Reader(DataReader);
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}
struct Writer(DataWriter);
impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}
struct MemoryStream(InMemoryRandomAccessStream);
impl Drop for MemoryStream {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

// The WinRT operations return different result types but share cancellation
// and status APIs. Never block indefinitely on synthesis or stream I/O.
macro_rules! narration_complete {
    ($call:expr, $cancel:expr, $deadline:expr) => {{
        let operation = $call.map_err(|_| FAILED)?;
        loop {
            if $cancel.load(Ordering::Acquire) {
                let _ = operation.Cancel();
                return Err(NARRATION_CANCELLED);
            }
            if Instant::now() >= $deadline {
                let _ = operation.Cancel();
                return Err(FAILED);
            }
            match operation.Status() {
                Ok(status) if status.0 == 0 => (),
                Ok(_) => break,
                Err(_) => {
                    let _ = operation.Cancel();
                    return Err(FAILED);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        operation.GetResults().map_err(|_| FAILED)?
    }};
}

fn narration_script_valid(text: &str) -> bool {
    !text.trim().is_empty()
        && text.encode_utf16().take(1501).count() <= 1500
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
}
fn narration_wave_header(bytes: &[u8]) -> bool {
    (44..=NARRATION_LIMIT).contains(&bytes.len())
        && &bytes[..4] == b"RIFF"
        && &bytes[8..12] == b"WAVE"
        && u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize == bytes.len() - 8
}

/// Windows may emit PCM as WAVEFORMATEX with a zero-length extension.
/// Remove only that empty field before review. The audio samples stay intact.
fn normalize_narration(mut wav: Vec<u8>) -> Result<Vec<u8>, &'static str> {
    if !narration_wave_header(&wav) {
        return Err(FAILED);
    }
    if wav.len() >= 46
        && &wav[12..16] == b"fmt "
        && wav[16..20] == 18u32.to_le_bytes()
        && wav[20..22] == 1u16.to_le_bytes()
        && wav[36..38] == [0, 0]
        && &wav[38..42] == b"data"
    {
        wav.drain(36..38);
        let size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&size.to_le_bytes());
        wav[16..20].copy_from_slice(&16u32.to_le_bytes());
    }
    musebench_platform::ordinary_profile::OrdinaryWorkLibrary::narration_duration(&wav).map_err(
        |_| "This Windows voice did not produce a supported PCM WAV within the three-minute limit.",
    )?;
    Ok(wav)
}

/// Synthesize the user's exact script locally, without a sound device or file.
/// The caller must validate the returned WAVE encoding before publication.
pub(crate) fn narration_wav(
    text: &str,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, String), &'static str> {
    if !narration_script_valid(text) {
        return Err(NARRATION_INVALID);
    }
    if cancel.load(Ordering::Acquire) {
        return Err(NARRATION_CANCELLED);
    }
    let _apt = Apartment::open()?;
    let voice = Voice(SpeechSynthesizer::new().map_err(|_| UNAVAILABLE)?);
    let name = voice
        .0
        .Voice()
        .and_then(|v| v.DisplayName())
        .map_err(|_| UNAVAILABLE)?
        .to_string_lossy();
    if name.trim().is_empty() || name.encode_utf16().count() > 512 {
        return Err(UNAVAILABLE);
    }
    let stream = SpeechStream(synthesize(&voice, text, cancel)?.ok_or(NARRATION_CANCELLED)?);
    if cancel.load(Ordering::Acquire) {
        return Err(NARRATION_CANCELLED);
    }
    let len = stream.0.Size().map_err(|_| FAILED)?;
    if !(44..=NARRATION_LIMIT as u64).contains(&len) {
        return Err(FAILED);
    }
    let input = stream.0.GetInputStreamAt(0).map_err(|_| FAILED)?;
    let reader = Reader(DataReader::CreateDataReader(&input).map_err(|_| FAILED)?);
    let deadline = Instant::now() + Duration::from_secs(12);
    let loaded = narration_complete!(reader.0.LoadAsync(len as u32), cancel, deadline);
    if u64::from(loaded) != len {
        return Err(FAILED);
    }
    let mut wav = vec![0u8; len as usize];
    reader.0.ReadBytes(&mut wav).map_err(|_| FAILED)?;
    if cancel.load(Ordering::Acquire) {
        return Err(NARRATION_CANCELLED);
    }
    Ok((normalize_narration(wav)?, name))
}

/// Preview only the supplied bytes; no resynthesis, temporary file or microphone.
pub(crate) fn preview_narration(wav: &[u8], cancel: &AtomicBool) -> Result<(), &'static str> {
    if !narration_wave_header(wav) {
        return Err(FAILED);
    }
    if cancel.load(Ordering::Acquire) {
        return Err(NARRATION_CANCELLED);
    }
    let _apt = Apartment::open()?;
    let stream = MemoryStream(InMemoryRandomAccessStream::new().map_err(|_| FAILED)?);
    let output = stream.0.GetOutputStreamAt(0).map_err(|_| FAILED)?;
    let writer = Writer(DataWriter::CreateDataWriter(&output).map_err(|_| FAILED)?);
    writer.0.WriteBytes(wav).map_err(|_| FAILED)?;
    let deadline = Instant::now() + Duration::from_secs(12);
    let written = narration_complete!(writer.0.StoreAsync(), cancel, deadline);
    if written as usize != wav.len() {
        return Err(FAILED);
    }
    if !narration_complete!(writer.0.FlushAsync(), cancel, deadline) {
        return Err(FAILED);
    }
    writer.0.DetachStream().map_err(|_| FAILED)?;
    drop(writer);
    if cancel.load(Ordering::Acquire) {
        return Err(NARRATION_CANCELLED);
    }
    stream.0.Seek(0).map_err(|_| FAILED)?;
    let source = MediaSource::CreateFromStream(&stream.0, &HSTRING::from("audio/wav"))
        .map_err(|_| FAILED)?;
    let result = play_source(&source, cancel);
    if cancel.load(Ordering::Acquire) {
        Err(NARRATION_CANCELLED)
    } else {
        result
    }
}

fn replace_links(s: &str, images: bool) -> String {
    let start = if images { "![" } else { "[" };
    let mut cursor = 0;
    let mut closes = s.match_indices(']').map(|p| p.0).peekable();
    let mut ends = s.match_indices(')').map(|p| p.0).peekable();
    let mut out = String::with_capacity(s.len());
    while let Some(offset) = s[cursor..].find(start) {
        let open = cursor + offset;
        let text = open + start.len();
        out.push_str(&s[cursor..open]);
        while closes.peek().is_some_and(|c| *c < text) {
            closes.next();
        }
        if let Some(&close) = closes.peek() {
            if (images || close > text) && s[close + 1..].starts_with('(') {
                while ends.peek().is_some_and(|e| *e < close + 2) {
                    ends.next();
                }
                if let Some(&end) = ends.peek() {
                    out.push_str(&s[text..close]);
                    cursor = end + 1;
                    continue;
                }
            }
        }
        out.push_str(start);
        cursor = text;
    }
    out.push_str(&s[cursor..]);
    out
}
fn spoken_text(input: &str) -> String {
    let mut rest = input;
    let mut plain = String::new();
    while let Some(start) = rest.find("```") {
        let after = &rest[start + 3..];
        let Some(end) = after.find("```") else {
            break;
        };
        plain.push_str(&rest[..start]);
        plain.push_str(" Code block. ");
        rest = &after[end + 3..];
    }
    plain.push_str(rest);
    replace_links(&replace_links(&plain, true), false).replace(['*', '#', '`', '_'], "")
}
fn phrase(rest: &str) -> (&str, &str) {
    let maximum = rest
        .char_indices()
        .nth(800)
        .map(|(at, _)| at)
        .unwrap_or(rest.len());
    if maximum == rest.len() {
        return (rest, "");
    }
    let end = rest[..maximum]
        .rfind(char::is_whitespace)
        .filter(|p| *p > maximum / 2)
        .unwrap_or(maximum);
    (&rest[..end], rest[end..].trim_start())
}
pub(super) fn read(text: &str, cancel: &AtomicBool) -> Result<(), &'static str> {
    let _apt = Apartment::open()?;
    let voice = Voice(SpeechSynthesizer::new().map_err(|_| UNAVAILABLE)?);
    voice
        .0
        .Voice()
        .and_then(|v| v.Id())
        .map_err(|_| UNAVAILABLE)?;
    let text = spoken_text(text);
    let mut rest = text.trim();
    while !rest.is_empty() && !cancel.load(Ordering::Acquire) {
        let (first, next) = phrase(rest);
        let Some(stream) = synthesize(&voice, first, cancel)? else {
            break;
        };
        let played = play(&stream, cancel);
        let _ = stream.Close();
        played?;
        rest = next;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn synthetic_narration_produces_bounded_wave_without_playback() {
        let cancel = AtomicBool::new(false);
        let (wav, name) = narration_wav("A synthetic local narration sample.", &cancel).unwrap();
        assert!(narration_wave_header(&wav));
        assert!(
            musebench_platform::ordinary_profile::OrdinaryWorkLibrary::narration_duration(&wav)
                .unwrap()
                > 0.0
        );
        let mut extended = wav.clone();
        extended.splice(36..36, [0, 0]);
        let size = (extended.len() - 8) as u32;
        extended[4..8].copy_from_slice(&size.to_le_bytes());
        extended[16..20].copy_from_slice(&18u32.to_le_bytes());
        assert_eq!(normalize_narration(extended.clone()).unwrap(), wav);
        extended[36] = 1;
        assert!(normalize_narration(extended).is_err());
        assert!(!name.trim().is_empty());
        assert!(narration_wav("", &cancel).is_err());
        assert!(narration_wav("bad\0script", &cancel).is_err());
        assert!(narration_wav(&"x".repeat(1501), &cancel).is_err());
        cancel.store(true, Ordering::Release);
        assert!(narration_wav("cancelled", &cancel).is_err());
    }

    #[::core::prelude::v1::test]
    fn installed_windows_voice_renders_plain_synthetic_text_without_playback() {
        assert_eq!(
            spoken_text("**Read** [this](https://invalid) ![image](about:blank) ```secret```"),
            "Read this image  Code block. "
        );
        let _apt = Apartment::open().unwrap();
        let synth = Voice(SpeechSynthesizer::new().unwrap());
        let stream = synthesize(
            &synth,
            "Local synthetic voice check.",
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
        assert!(stream.Size().unwrap() > 44);
        assert!(stream
            .ContentType()
            .unwrap()
            .to_string_lossy()
            .starts_with("audio/"));
        stream.Close().unwrap();
    }
}
