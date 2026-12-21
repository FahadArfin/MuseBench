//! Source-only waveform decode on a private MTA. Never creates a sound device.
use musebench_core::work::waveform::{
    Decoded, Recipe, MAX_DECODED_BYTES, MAX_SECONDS, MAX_SOURCE_BYTES,
};
use std::time::{Duration, Instant};
use windows::{
    core::Result as WinResult,
    Win32::{
        Foundation::{E_ABORT, E_INVALIDARG},
        Media::MediaFoundation::*,
    },
};

#[path = "work_audio_waveform_file.rs"]
mod file;
pub(crate) use file::decode_file;

pub(crate) fn decode(
    bytes: &[u8],
    media_type: &str,
    recipe: Recipe,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Decoded, String> {
    if bytes.is_empty() || bytes.len() > MAX_SOURCE_BYTES || !current() {
        return Err("Waveform input exceeds 32 MiB or read was cancelled".into());
    }
    let end = Instant::now() + Duration::from_secs(45);
    let alive = || current() && Instant::now() < end;
    let source_duration = if media_type == "audio/wav" {
        super::audio::wave_duration(bytes)?
    } else {
        if !matches!(media_type, "audio/mp4" | "video/mp4") {
            return Err("Waveform decoder supports managed PCM WAVE or AAC in MP4".into());
        }
        let (video, audio) = super::container::local_tracks(bytes)?;
        if !audio || video != (media_type == "video/mp4") {
            return Err("The managed media has no supported audio stream".into());
        }
        super::container::duration(bytes)?
    };
    if media_type == "audio/wav" && recipe == Recipe::SourceFirstChannel {
        let wave = super::audio::Wave::read(bytes)?;
        let count = wave
            .len()
            .min(MAX_SECONDS * wave.rate)
            .min(MAX_DECODED_BYTES / 4);
        let mut samples = Vec::with_capacity(count);
        for i in 0..count {
            if i % 4096 == 0 && !alive() {
                return Err("Waveform read cancelled".into());
            }
            samples.push(wave.pcm(i, 0) as f32);
        }
        return Decoded::pool(
            &samples,
            wave.rate as u32,
            wave.channels as u32,
            recipe,
            source_duration,
            count < wave.len(),
            &alive,
        );
    }
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("Work source waveform".into())
            .spawn_scoped(scope, || {
                let _mta = super::h264::Mta::open()?;
                read(
                    bytes,
                    recipe,
                    source_duration,
                    if media_type == "audio/wav" {
                        super::container::AudioEdit::default()
                    } else {
                        super::container::audio_edit(bytes)?
                    },
                    &alive,
                )
            })
            .map_err(|_| "Windows waveform reader could not start")?
            .join()
            .map_err(|_| "Windows waveform reader stopped")?
    })
}
fn read(
    bytes: &[u8],
    recipe: Recipe,
    source_duration: f64,
    edit: super::container::AudioEdit,
    current: &impl Fn() -> bool,
) -> Result<Decoded, String> {
    let (requests, callback) = super::footage::asynchronous::Requests::new()?;
    let reader = super::footage::audio_byte_reader(bytes, current, &callback, edit.hide)?;
    read_reader(reader, requests, recipe, source_duration, edit, current)
}
// Map a single forward decode into the requested movie interval. Each destination
// sample is written at most once, even when several edits replay the same source.
struct Timeline {
    spans: Vec<super::container::AudioSpan>,
    cursor: usize,
    until: usize,
}
impl Timeline {
    fn new(mut spans: Vec<super::container::AudioSpan>, cap: usize) -> Result<Self, &'static str> {
        let mut until = 0;
        let mut previous = 0;
        for span in &mut spans {
            if span.start < previous {
                return Err("Overlapping waveform edits");
            }
            span.len = span.len.min(cap.saturating_sub(span.start));
            previous = span.start + span.len;
            if let Some(source) = span.source.filter(|_| span.len > 0) {
                until = until.max(
                    source
                        .checked_add(span.len)
                        .ok_or("Invalid waveform source length")?,
                );
            }
        }
        Ok(Self {
            spans,
            cursor: 0,
            until,
        })
    }

    fn append(
        &mut self,
        samples: &mut [f32],
        raw: &[u8],
        stride: usize,
        gain: f32,
        current: &impl Fn() -> bool,
    ) -> WinResult<()> {
        let end = self
            .cursor
            .checked_add(raw.len() / stride)
            .ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
        for span in &self.spans {
            let Some(source) = span.source.filter(|_| span.len > 0) else {
                continue;
            };
            let from = source.max(self.cursor);
            let to = (source + span.len).min(end);
            if from >= to {
                continue;
            }
            let start = span.start + (from - source);
            let bytes = &raw[(from - self.cursor) * stride..(to - self.cursor) * stride];
            for (i, frame) in bytes.chunks_exact(stride).enumerate() {
                if i % 4096 == 0 && !current() {
                    return Err(E_ABORT.into());
                }
                samples[start + i] = f32::from_le_bytes(frame[..4].try_into().unwrap()) * gain;
            }
        }
        self.cursor = end;
        Ok(())
    }

    fn finish(&self, rate: u32, native_rate: u32) -> bool {
        // Only codec rounding/padding at EOF may be missing. Never accept a
        // selected range that starts beyond the actual decoded samples.
        let tail = (1024 * rate).div_ceil(native_rate) as usize;
        self.until.saturating_sub(self.cursor) <= tail
            && self
                .spans
                .iter()
                .all(|s| s.len == 0 || s.source.is_none_or(|at| at < self.cursor))
    }
}

fn read_reader(
    reader: IMFSourceReader,
    mut requests: super::footage::asynchronous::Requests,
    recipe: Recipe,
    source_duration: f64,
    edit: super::container::AudioEdit,
    current: &impl Fn() -> bool,
) -> Result<Decoded, String> {
    let mut failure = None;
    let mut read = || -> WinResult<(Vec<f32>, u32, u32, bool)> {
        unsafe {
            let stream = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
            let native = reader.GetNativeMediaType(stream, 0)?;
            let channels = native.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
            let native_rate = native.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            if !(1..=2).contains(&channels) || !(8000..=192000).contains(&native_rate) {
                return Err(E_INVALIDARG.into());
            }
            let (output_channels, rate) = if recipe == Recipe::ManagedMono {
                (1, 8000)
            } else {
                (channels, native_rate)
            };
            let ty = MFCreateMediaType()?;
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            ty.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            ty.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, output_channels)?;
            ty.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
            ty.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32)?;
            ty.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, output_channels * 4)?;
            ty.SetUINT32(
                &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                rate * output_channels * 4,
            )?;
            reader.SetStreamSelection(stream, true)?;
            reader.SetCurrentMediaType(stream, None, &ty)?;
            let actual = reader.GetCurrentMediaType(stream)?;
            if actual.GetGUID(&MF_MT_SUBTYPE)? != MFAudioFormat_Float
                || actual.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? != output_channels
                || actual.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)? != rate
            {
                return Err(E_INVALIDARG.into());
            }
            let cap = (MAX_SECONDS * rate as usize).min(MAX_DECODED_BYTES / 4);
            // The original derivative uses -t min(container duration, 600), excluding AAC tail padding.
            let cap = cap.min((source_duration * f64::from(rate)).round() as usize);
            let spans = edit.spans(rate).map_err(|error| {
                failure = Some(error.to_owned());
                windows::core::Error::from(E_INVALIDARG)
            })?;
            let mut timeline = Timeline::new(spans, cap).map_err(|error| {
                failure = Some(error.to_owned());
                windows::core::Error::from(E_INVALIDARG)
            })?;
            let edited = !timeline.spans.is_empty();
            let (gap, mut skip) = edit.frames(rate);
            let gain = if recipe == Recipe::ManagedMono && channels == 2 {
                std::f32::consts::SQRT_2
            } else {
                1.
            };
            let mut samples = Vec::new();
            let silence = if edited { cap } else { gap.min(cap) };
            samples
                .try_reserve_exact(silence)
                .map_err(|_| windows::core::Error::from(E_INVALIDARG))?;
            samples.resize(silence, 0.0);
            let mut ended = false;
            for _ in 0..100000 {
                if edited && timeline.cursor >= timeline.until {
                    break;
                }
                if !current() {
                    return Err(E_ABORT.into());
                }
                let stride = output_channels as usize * 4;
                let reply = requests
                    .waveform(&reader, stride, current)
                    .map_err(|error| {
                        failure = Some(error);
                        windows::core::Error::from(E_ABORT)
                    })?;
                let flags = reply.flags;

                if flags
                    & (MF_SOURCE_READERF_ERROR.0
                        | MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0
                        | MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED.0) as u32
                    != 0
                {
                    return Err(E_INVALIDARG.into());
                }
                if let Some((_, raw)) = reply.sample {
                    if edited {
                        timeline.append(&mut samples, &raw, stride, gain, current)?;
                    } else {
                        let frames = raw.len() / stride;
                        let omit = super::container::consume_audio_priming(&mut skip, frames);
                        let take = (frames - omit).min(cap - samples.len());
                        samples
                            .try_reserve_exact(take)
                            .map_err(|_| windows::core::Error::from(E_INVALIDARG))?;
                        for frame in raw.chunks_exact(stride).skip(omit).take(take) {
                            samples.push(f32::from_le_bytes(frame[..4].try_into().unwrap()) * gain);
                        }
                    }
                }

                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    ended = true;
                    break;
                }
                if !edited && samples.len() == cap {
                    break;
                }
            }
            if edited {
                if (!ended && timeline.cursor < timeline.until)
                    || !timeline.finish(rate, native_rate)
                {
                    failure =
                        Some("Decoded audio ended before the requested waveform edits".into());
                    return Err(E_INVALIDARG.into());
                }
            } else if !ended && samples.len() < cap {
                return Err(E_ABORT.into());
            }
            Ok((
                samples,
                rate,
                channels,
                (edited || !ended)
                    && cap as f64 / f64::from(rate) + 1.0 / f64::from(rate) < source_duration,
            ))
        }
    };
    let (samples, rate, channels, truncated) = read().map_err(|e| {
        failure.unwrap_or_else(|| format!("Windows waveform decode unavailable ({})", e.code()))
    })?;
    Decoded::pool(
        &samples,
        rate,
        channels,
        recipe,
        source_duration,
        truncated,
        current,
    )
}

#[cfg(test)]
mod timeline_tests {
    use super::super::container::AudioSpan;
    use super::Timeline;

    fn media(start: usize, source: usize, len: usize) -> AudioSpan {
        AudioSpan {
            start,
            source: Some(source),
            len,
        }
    }

    #[::core::prelude::v1::test]
    fn waveform_maps_gaps_reordered_and_repeated_ranges_across_blocks() {
        let spans = vec![
            AudioSpan {
                start: 0,
                source: None,
                len: 2,
            },
            media(2, 2, 2),
            media(4, 0, 3),
            media(7, 1, 3),
        ];
        let mut samples = [0.; 9];
        let mut timeline = Timeline::new(spans, samples.len()).unwrap();
        for block in [[1_f32, 2.], [3., 4.]] {
            let raw: Vec<_> = block.into_iter().flat_map(f32::to_le_bytes).collect();
            timeline
                .append(&mut samples, &raw, 4, 1., &|| true)
                .unwrap();
        }
        assert!(timeline.finish(48_000, 48_000));
        assert_eq!(samples, [0., 0., 3., 4., 1., 2., 3., 2., 3.]);
    }

    #[::core::prelude::v1::test]
    fn waveform_bounds_missing_audio_and_rejects_invalid_spans() {
        assert!(Timeline::new(vec![media(0, usize::MAX, 1)], 1).is_err());
        assert!(Timeline::new(vec![media(0, 0, 2), media(1, 0, 1)], 3).is_err());
        let mut timeline = Timeline::new(vec![media(0, 0, 1100)], 1100).unwrap();
        timeline.cursor = 75;
        assert!(!timeline.finish(48_000, 48_000));
        timeline.cursor += 1;
        assert!(timeline.finish(48_000, 48_000));
        assert!(!Timeline::new(vec![media(0, 0, 1)], 1)
            .unwrap()
            .finish(48_000, 48_000));
    }
}
