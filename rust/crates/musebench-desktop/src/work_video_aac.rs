//! Encode and independently read the Windows AAC track in a private MP4 byte stream.
use std::{ptr, time::Instant};
use windows::{
    core::{Interface, Result as WinResult},
    Win32::{
        Foundation::{E_ABORT, E_FAIL, E_INVALIDARG},
        Media::MediaFoundation::*,
    },
};
// Unlock Media Foundation buffers on every exit, including panic unwinding.
// Normal completion still propagates an Unlock failure to the decoder.
pub(super) struct BufferUnlock<F: FnOnce() -> WinResult<()>>(pub(super) Option<F>);
impl<F: FnOnce() -> WinResult<()>> BufferUnlock<F> {
    pub(super) fn finish(mut self) -> WinResult<()> {
        match self.0.take() { Some(unlock) => unlock(), None => Ok(()) }
    }
}
impl<F: FnOnce() -> WinResult<()>> Drop for BufferUnlock<F> {
    fn drop(&mut self) { if let Some(unlock) = self.0.take() { let _ = unlock(); } }
}

const RATE: u32 = 48000;
#[path = "work_audio_frames.rs"]
pub(super) mod frames;
#[path = "work_vorbis_decode.rs"]
pub(super) mod vorbis;
#[path = "work_pcm_windows.rs"]
pub(super) mod pcm_windows;
#[path = "work_video_movie_audio.rs"]
mod movie_audio;

#[cfg(test)]
#[::core::prelude::v1::test]
fn iso_multiple_edits_align_buffered_and_pinned_sound_and_peaks() {
    use musebench_core::work::waveform::Recipe;
    use std::{fs::File, io::Write, os::windows::fs::OpenOptionsExt, sync::Arc, time::Duration};

    // The fixture stores moov after mdat. Grow only the last (audio) edit
    // list and its ancestors, leaving the sample offsets and duration intact.
    let mut bytes = include_bytes!("../tests/fixtures/leading-edit.mp4").to_vec();
    let mut end = bytes.len();
    let mut list = 0;
    for kind in [b"elst", b"edts", b"trak", b"moov"] {
        end = bytes[..end].windows(4).rposition(|v| v == kind).unwrap();
        let size = u32::from_be_bytes(bytes[end - 4..end].try_into().unwrap());
        if kind == b"elst" {
            assert_eq!(size, 40);
            list = end;
        }
        bytes[end - 4..end].copy_from_slice(&(size + 36).to_be_bytes());
    }
    let mut entries = 5u32.to_be_bytes().to_vec();
    for source in [-1i32, 24000, -1, 2048, 24000] {
        entries.extend(12000u32.to_be_bytes());
        entries.extend(source.to_be_bytes());
        entries.extend(65536u32.to_be_bytes());
    }
    bytes.splice(list + 8..list + 36, entries);
    let path = std::env::temp_dir().join(format!("muse-edits-{}.mp4", std::process::id()));
    let mut file = File::options().create_new(true).read(true).write(true)
        .custom_flags(0x04000000).open(path).unwrap(); // FILE_FLAG_DELETE_ON_CLOSE
    file.write_all(&bytes).unwrap();
    let file = Arc::new(file);
    let current = || true;
    let _mta = super::h264::Mta::open().unwrap();
    let movie = super::footage::movies::Original::open(
        file.clone(), "video/mp4", bytes.len() as u64, &current,
    ).unwrap();
    let mut ranges = pcm_windows::Windows::default();
    ranges.add(0., 1.25).unwrap();
    for source in [None, Some(&movie)] {
        let decoded = decode_original(&bytes, source, Input::Movie { video: true }, &ranges,
            512_000, Instant::now() + Duration::from_secs(15), &current).unwrap();
        assert!((decoded.delay - 0.25).abs() < 0.001);
        assert!(decoded.layout.offset(0).is_some());
        assert_eq!(decoded.layout.offset(12000), None);
        assert_ne!(decoded.layout.offset(24000), decoded.layout.offset(0));
        assert_eq!(decoded.layout.offset(36000), decoded.layout.offset(0));
    }
    for recipe in [Recipe::ManagedMono, Recipe::SourceFirstChannel] {
        let buffered = super::waveform::decode(&bytes, "video/mp4", recipe, &current).unwrap();
        let pinned = super::waveform::decode_file(&file, "video/mp4", bytes.len() as u64, recipe, &current).unwrap();
        for wave in [buffered, pinned] {
            let peak = |t: f64| wave.peaks[(t * wave.peaks.len() as f64 / wave.duration_seconds) as usize];
            assert!(peak(0.1) < 0.001 && peak(0.6) < 0.001);
            assert!(peak(0.35) > 0.02 && peak(0.85) > 0.02 && peak(1.1) > 0.02);
        }
    }
    let mut original = vec![0; bytes.len()];
    use std::os::windows::fs::FileExt;
    assert_eq!(file.seek_read(&mut original, 0).unwrap(), bytes.len());
    assert_eq!(original, bytes);
}

/// Run the same decoder and timing checks as export, retaining no PCM.
pub(super) fn probe_matroska(
    bytes: &[u8],
    movie: &super::matroska::Movie,
    origin_100ns: i64,
    current: &impl Fn() -> bool,
) -> Result<(), String> {
    if !current() { return Err("Movie audio inspection cancelled".into()); }
    if movie.audio.is_none() { return Ok(()); }
    movie_audio::decode(bytes, movie, origin_100ns, &pcm_windows::Windows::default(), 0, current, None)?;
    Ok(())
}

fn movie_origin(
    bytes: &[u8],
    movie: &super::matroska::Movie,
    deadline: Instant,
    active: &impl Fn() -> bool,
) -> Result<i64, String> {
    if !active() { return Err("Movie audio preparation stopped".into()); }
    if movie.audio == Some("Opus") {
        // Media Foundation can offset the whole presentation. Use the
        // compositor's first decoded picture on that same presentation clock.
        let media = if movie.webm { "video/webm" } else { "video/x-matroska" };
        let mut picture = super::footage::Footage::open_managed(bytes, media, active)?;
        picture.at(0., deadline, active)?;
        picture.origin_100ns().ok_or_else(|| "Missing decoded movie video clock".into())
    } else {
        // Vorbis packets retain the original Matroska segment timestamps.
        Ok(0)
    }
}

pub(super) fn decode_matroska(
    bytes: &[u8],
    movie: &super::matroska::Movie,
    windows: &pcm_windows::Windows,
    budget: usize,
    deadline: Instant,
    current: &impl Fn() -> bool,
) -> Result<Decoded, String> {
    let active = || current() && Instant::now() < deadline;
    let origin = movie_origin(bytes, movie, deadline, &active)?;
    movie_audio::decode(bytes, movie, origin, windows, budget, &active, None)
}

/// Segment-relative signed 16-bit PCM for waveform and extraction. Callers
/// hold the selected source and publish only after successful EOS checks.
pub(super) fn visit_matroska(
    bytes: &[u8],
    movie: &super::matroska::Movie,
    deadline: Instant,
    current: &impl Fn() -> bool,
    mut push: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let active = || current() && Instant::now() < deadline;
    let origin = movie_origin(bytes, movie, deadline, &active)?;
    movie_audio::decode(
        bytes, movie, origin, &pcm_windows::Windows::default(), 0, &active, Some(&mut push),
    )?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    Movie { video: bool },
    Mp3(frames::Timing),
    Adts(frames::Timing),
}

impl Input {
    pub(super) fn elementary(
        bytes: &[u8],
        adts: bool,
        current: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        let timing = frames::buffered(bytes, adts, current)?;
        Ok(if adts {
            Self::Adts(timing)
        } else {
            Self::Mp3(timing)
        })
    }
    pub(super) fn timing(self) -> Option<frames::Timing> {
        match self {
            Self::Movie { .. } => None,
            Self::Mp3(t) | Self::Adts(t) => Some(t),
        }
    }
    fn accepts(self, subtype: windows::core::GUID, channels: u32, rate: u32) -> bool {
        if !(1..=2).contains(&channels) || !(8000..=192000).contains(&rate) {
            return false;
        }
        if let Some(t) = self.timing() {
            if (t.channels, t.rate) != (channels, rate) {
                return false;
            }
        }
        match self {
            Self::Movie { .. } => subtype == MFAudioFormat_AAC,
            Self::Adts(_) => subtype == MFAudioFormat_AAC || subtype == MFAudioFormat_ADTS,
            Self::Mp3(_) => subtype == MFAudioFormat_MP3,
        }
    }
}
fn pcm(ch: u32, rate: u32) -> WinResult<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, ch)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate * ch * 2)?;
        t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, ch * 2)?;
        Ok(t)
    }
}
/// Require actual PCM from the reviewed stream before the source is committed.
pub(super) fn probe(bytes: &[u8], input: Input, current: &impl Fn() -> bool) -> Result<(), String> {
    let (mut requests, callback) = super::footage::asynchronous::Requests::new()?;
    let reader = super::footage::byte_reader(bytes, current, &callback)?;
    probe_reader(reader, &mut requests, input, current)
}
pub(super) fn probe_reader(
    reader: IMFSourceReader, requests: &mut super::footage::asynchronous::Requests,
    input: Input, current: &impl Fn() -> bool,
) -> Result<(), String> {
    let mut failure = None;
    let mut read = || -> WinResult<()> {
        unsafe {
            let track = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
            let native = reader.GetNativeMediaType(track, 0)?;
            let channels = native.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
            let rate = native.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            if !input.accepts(native.GetGUID(&MF_MT_SUBTYPE)?, channels, rate) {
                return Err(E_INVALIDARG.into());
            }
            reader.SetStreamSelection(track, true)?;
            reader.SetCurrentMediaType(track, None, &pcm(channels, rate)?)?;
            for _ in 0..64 {
                if !current() {
                    return Err(E_ABORT.into());
                }
                let reply = requests.pcm(&reader, channels as usize * 2, 8 * 1024 * 1024, current)
                    .map_err(|error| {
                        failure = Some(error);
                        windows::core::Error::from(E_ABORT)
                    })?;
                let flags = reply.flags;
                if flags
                    & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0)
                        as u32
                    != 0
                {
                    return Err(E_FAIL.into());
                }
                if let Some((_, block)) = reply.sample {
                    if block.len() >= channels as usize * 2 {
                        return Ok(());
                    }
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
            Err(E_FAIL.into())
        }
    };
    read().map_err(|e| failure.unwrap_or_else(|| format!("Could not decode the selected audio stream ({})", e.code())))
}
pub(super) struct Decoded {
    pub(super) samples: Vec<u8>,
    pub(super) layout: pcm_windows::Layout,
    pub(super) channels: usize,
    pub(super) rate: usize,
    pub(super) delay: f64,
}
pub(super) fn decode(
    bytes: &[u8],
    input: Input,
    windows: &pcm_windows::Windows,
    budget: usize,
    deadline: Instant,
    current: &impl Fn() -> bool,
) -> Result<Decoded, String> {
    decode_original(bytes, None, input, windows, budget, deadline, current)
}
pub(super) fn decode_original(
    bytes: &[u8], original: Option<&super::footage::movies::Original>, input: Input,
    windows: &pcm_windows::Windows, budget: usize, deadline: Instant,
    current: &impl Fn() -> bool,
) -> Result<Decoded, String> {
    let active = || current() && Instant::now() < deadline;
    if original.is_some_and(|movie| !movie.audio || !matches!(input, Input::Movie { video: true })) {
        return Err("The retained movie has no compatible AAC stream".into());
    }
    let edit = match input {
        Input::Movie { .. } => super::container::audio_edit(
            original.map_or(bytes, |movie| movie.header.bytes.as_slice())
        )?,
        _ => super::container::AudioEdit::default(),
    };
    // A clip may be buffered for a single-frame preview but file-backed in a
    // larger selection. Both must rebase AAC to the same displayed picture,
    // even when the first coded packet is reordered by the H.264 decoder.
    let video_start = if matches!(input, Input::Movie { video: true }) {
        let mut picture = match original {
            Some(movie) => super::footage::Footage::open_file(movie, &active)?,
            None => super::footage::Footage::open(bytes, &active)?,
        };
        picture.at(0., deadline, &active)?;
        Some(picture.origin_100ns().ok_or("Missing movie presentation clock")?)
    } else {
        None
    };
    let (mut requests, callback) = super::footage::asynchronous::Requests::new()?;
    let reader = match original {
        Some(movie) => {
            let hide = edit.hide.map(|offset| offset.checked_add(movie.audio_offset())
                .ok_or("Audio metadata offset overflow")).transpose()?;
            movie.open_audio_reader(&active, &callback, hide)?
        }
        None => super::footage::audio_byte_reader(bytes, &active, &callback, edit.hide)?,
    };
    let mut failure = None;
    let mut decode = || -> WinResult<Decoded> {
        unsafe {
            let track = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
            let native = reader.GetNativeMediaType(track, 0)?;
            let ch = native.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
            let rate = native.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            if !input.accepts(native.GetGUID(&MF_MT_SUBTYPE)?, ch, rate) {
                return Err(E_INVALIDARG.into());
            }
            let stride = 2 * ch as usize;
            reader.SetStreamSelection(track, true)?;
            reader.SetCurrentMediaType(track, None, &pcm(ch, rate)?)?;
            let mut capture = None::<pcm_windows::Capture>;
            let mut delay = 0.;
            let mut first = None;
            let mut seeking = false;
            let mut last_seek = None;
            let mut events = 0;
            loop {
                if !active() || events > 2_000_000 {
                    return Err(E_ABORT.into());
                }
                events += 1;
                let reply = requests.pcm(&reader, stride, 8 * 1024 * 1024, &active)
                    .map_err(|error| {
                        failure = Some(error);
                        windows::core::Error::from(E_ABORT)
                    })?;
                let (flags, at) = (reply.flags, reply.at);
                if let Some((_, block)) = reply.sample {
                    let origin = *first.get_or_insert(at);
                    if capture.is_none() {
                        let invalid = || windows::core::Error::from(E_INVALIDARG);
                        let mut spans = edit.spans(rate).map_err(|_| invalid())?;
                        // Edited samples come from the unedited track. Expose leading
                        // silence as a clock offset and preserve interior silence in the map.
                        delay = if spans.is_empty() {
                            origin.checked_sub(video_start.unwrap_or(origin))
                                .ok_or_else(invalid)? as f64 / 10_000_000.
                        } else {
                            let first_media = spans.iter().position(|s| s.source.is_some())
                                .ok_or_else(invalid)?;
                            spans.drain(..first_media);
                            let gap = spans[0].start;
                            for span in &mut spans { span.start -= gap; }
                            gap as f64 / f64::from(rate) - video_start.unwrap_or(0) as f64 / 10_000_000.
                        };
                        if delay.abs() > 7200. { return Err(E_INVALIDARG.into()); }
                        let selected = if spans.is_empty() {
                            let timing = input.timing();
                            windows.capture(rate as usize, ch as usize, delay,
                                timing.map_or(0, |t| t.skip), timing.map(|t| t.samples), budget)
                        } else {
                            windows.capture_edits(rate as usize, ch as usize, delay, &spans, budget)
                        }.map_err(|_| invalid())?;
                        capture = Some(selected);
                    }
                    let capture = capture.as_mut().ok_or_else(|| windows::core::Error::from(E_FAIL))?;
                    // A single edit may use distant cuts of one large source.
                    // Seek once per gap, allowing a second of AAC preroll. A
                    // coarse keyframe seek must never skip a requested sample.
                    if let Some(head) = capture.next_requested().filter(|&head| {
                        original.is_some() && !seeking && last_seek != Some(head)
                            && head.saturating_sub(capture.raw_frames) >= 2 * rate as usize
                    }) {
                        let preroll = head - rate as usize;
                        let ticks = frame_ticks_at_rate(preroll, rate)?;
                        let target = origin.checked_add(ticks)
                            .ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
                        drop(block);
                        super::footage::seek(&reader, target)?;
                        last_seek = Some(head);
                        seeking = true;
                        continue;
                    }
                    let f = at.checked_sub(origin).ok_or_else(|| windows::core::Error::from(E_INVALIDARG))? as f64 * rate as f64 / 10_000_000.;
                    if seeking {
                        if f < -0.5 { return Err(E_INVALIDARG.into()); }
                        capture.resume_before_window(f.round() as usize)
                            .map_err(|_| windows::core::Error::from(E_INVALIDARG))?;
                        seeking = false;
                    }
                    let expected = capture.raw_frames;
                    if (f - expected as f64).abs() > rate as f64 * 0.05 {
                        return Err(E_INVALIDARG.into());
                    }
                    let len = block.len();
                    if expected + len / stride > rate as usize * 7201 + 16384 {
                        return Err(E_INVALIDARG.into());
                    }
                    let result = capture.append(len / stride, |r, samples| {
                        samples.extend_from_slice(&block[r.start * stride..r.end * stride]);
                    });
                    result.map_err(|_| windows::core::Error::from(E_INVALIDARG))?;
                    if original.is_some() && capture.complete() { break; }
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
            if seeking { return Err(E_FAIL.into()); }
            let capture = capture.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            // The same reviewed Xing/LAME clock drives waveform, playback and
            // export. Exclude the metadata frame, encoder delay and tail padding.
            if let Some(timing) = input.timing() {
                let needed = timing.skip + timing.samples;
                if capture.raw_frames < needed || capture.raw_frames - needed > 8192 {
                    return Err(E_INVALIDARG.into());
                }
            }
            capture.finish_checked(rate as usize, ch as usize, delay)
                .map_err(|_| windows::core::Error::from(E_INVALIDARG))
        }
    };
    decode().map_err(|e| {
        if let Some(error) = failure { return error; }
        format!(
            "Windows could not read the reviewed soundtrack ({})",
            e.code()
        )
    })
}
pub(super) const AAC_BYTES_PER_SECOND: u32 = 24_000;
pub(super) fn add(writer: &IMFSinkWriter) -> WinResult<u32> {
    unsafe {
        let types = MFTranscodeGetAudioOutputAvailableTypes(
            &MFAudioFormat_AAC,
            MFT_ENUM_FLAG_ALL.0 as u32,
            None,
        )?;
        for i in 0..types.GetElementCount()? {
            let ty: IMFMediaType = types.GetElement(i)?.cast()?;
            if ty.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).ok() == Some(RATE)
                && ty.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok() == Some(2)
                && ty.GetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND).ok() == Some(AAC_BYTES_PER_SECOND)
            {
                let index = writer.AddStream(&ty)?;
                writer.SetInputMediaType(index, &pcm(2, RATE)?, None)?;
                return Ok(index);
            }
        }
        Err(E_INVALIDARG.into())
    }
}
// Convert the frame clock without overflowing intermediate arithmetic or narrowing.
fn frame_ticks(frames: usize) -> WinResult<i64> {
    frame_ticks_at_rate(frames, RATE)
}

fn frame_ticks_at_rate(frames: usize, rate: u32) -> WinResult<i64> {
    if rate == 0 { return Err(E_INVALIDARG.into()); }
    let ticks = (frames as u128) * 10_000_000 / u128::from(rate);
    i64::try_from(ticks).map_err(|_| E_INVALIDARG.into())
}

pub(super) fn write(
    writer: &IMFSinkWriter,
    index: u32,
    at: usize,
    bytes: &[u8],
) -> WinResult<usize> {
    unsafe {
        if bytes.len() % 4 != 0 || bytes.len() > RATE as usize * 4 {
            return Err(E_INVALIDARG.into());
        }
        if bytes.is_empty() {
            return Ok(0);
        }
        let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
        let mut dst = ptr::null_mut();
        buffer.Lock(&mut dst, None, None)?;
        // The buffer owns the allocation. The pointer is valid only until
        // Unlock, on this thread, while the buffer remains borrowed here.
        let unlock = BufferUnlock(Some(|| buffer.Unlock()));
        if dst.is_null() {
            unlock.finish()?;
            return Err(E_FAIL.into());
        }
        ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        unlock.finish()?;
        buffer.SetCurrentLength(bytes.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        let frames = bytes.len() / 4;
        let end = at.checked_add(frames).ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
        let start_ticks = frame_ticks(at)?;
        let end_ticks = frame_ticks(end)?;
        sample.SetSampleTime(start_ticks)?;
        sample.SetSampleDuration(end_ticks - start_ticks)?;
        writer.WriteSample(index, &sample)?;
        Ok(frames)
    }
}
pub(super) fn verify(
    source: &IMFByteStream,
    frames: usize,
    deadline: Instant,
    current: &impl Fn() -> bool,
) -> WinResult<()> {
    unsafe {
        source.SetCurrentPosition(0)?;
        let wrapper = MFCreateMFByteStreamWrapper(source)?;
        let track = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        let (mut inspection, reader) = super::footage::asynchronous::Inspection::open(&wrapper, track)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(track, true)?;
        let native = reader.GetNativeMediaType(track, 0)?;
        if native.GetGUID(&MF_MT_SUBTYPE)? != MFAudioFormat_AAC
            || native.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? != 2
            || native.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)? != RATE
        {
            return Err(E_FAIL.into());
        }
        reader.SetCurrentMediaType(track, None, &pcm(2, RATE)?)?;
        let mut count = 0usize;
        let mut events = 0usize;
        let mut first = None;
        let mut last = None;
        let mut end = 0;
        loop {
            if Instant::now() > deadline || !current() || events > frames / 128 + 128 {
                return Err(E_ABORT.into());
            }
            events += 1;
            let result = inspection.next(&reader, deadline, current)?;
            let flags = result.flags;
            let at = result.at;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err(E_FAIL.into());
            }
            if let Some((len, duration)) = result.sample {
                let len = len as usize;
                if len == 0 || len % 4 != 0 || duration <= 0 || last.is_some_and(|v| v >= at) {
                    return Err(E_FAIL.into());
                }
                first.get_or_insert(at);
                last = Some(at);
                end = at.checked_add(duration).ok_or_else(|| windows::core::Error::from(E_FAIL))?;
                count = count.checked_add(len / 4).ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        // AAC packets contain 1024 PCM frames and the codec may insert lead/trailing padding.
        let planned = frame_ticks(frames)?;
        if count.abs_diff(frames) > 4096
            || first.is_none_or(|v: i64| v.unsigned_abs() > 1_000_000)
            || end.abs_diff(planned) > 1_500_000
        {
            return Err(E_FAIL.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn frame_ticks_handles_long_and_out_of_range_timelines() {
        assert_eq!(frame_ticks(0).unwrap(), 0);
        assert_eq!(frame_ticks(48_000 * 7200).unwrap(), 72_000_000_000);
        assert_eq!(frame_ticks_at_rate(192_000 * 7200, 192_000).unwrap(), 72_000_000_000);
        assert!(frame_ticks_at_rate(1, 0).is_err());
        if usize::BITS >= 64 {
            assert!(frame_ticks(usize::MAX).is_err());
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn buffer_unlock_runs_once_on_finish_and_unwind() {
    use std::cell::Cell;
    let calls = Cell::new(0);
    BufferUnlock(Some(|| { calls.set(calls.get() + 1); Ok(()) })).finish().unwrap();
    assert_eq!(calls.get(), 1);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = BufferUnlock(Some(|| { calls.set(calls.get() + 1); Ok(()) }));
        panic!("fixture panic");
    }));
    assert_eq!(calls.get(), 2);
}
