//! Match the reviewed Matroska segment clock to the picture compositor.
//! Both import and render run to EOS. Retain only the requested PCM spans.
use super::super::{footage, matroska::Movie};
use super::{Decoded, pcm, pcm_windows::{Capture, Windows}, vorbis};
use std::ops::Range;
use windows::{Win32::Media::MediaFoundation::*, core::GUID};

// WAVE_FORMAT_OPUS in the standard audio subtype GUID template. Never
// accept an arbitrary audio stream simply because Windows can convert it.
const OPUS: GUID = GUID::from_u128(0x0000704f_0000_0010_8000_00aa00389b71);

type Visitor<'sink> = &'sink mut dyn FnMut(&[u8]) -> Result<(), String>;

struct Clock<'a, 'sink> {
    movie: &'a Movie,
    rate: usize,
    channels: usize,
    tolerance: usize,
    limit: usize,
    previous: Option<f64>,
    pcm_frames: usize,
    capture: Capture,
    visitor: Option<Visitor<'sink>>,
    scratch: Vec<u8>,
}

impl<'a, 'sink> Clock<'a, 'sink> {
    fn new(
        movie: &'a Movie,
        windows: &Windows,
        budget: usize,
        visitor: Option<Visitor<'sink>>,
    ) -> Result<Self, String> {
        if !(8000..=192000).contains(&movie.audio_rate)
            || !(1..=2).contains(&movie.audio_channels)
            || !(0.0 < movie.tick_seconds && movie.tick_seconds <= 0.05)
            || !(0.0 < movie.duration && movie.duration <= 7200.)
            || !(0.0..=movie.duration).contains(&movie.video_start)
            || !(0.0..=movie.duration).contains(&movie.audio_start)
            || !(1..=2_000_000).contains(&movie.audio_packets)
        {
            return Err("Unsupported Matroska soundtrack parameters".into());
        }
        let rate = movie.audio_rate as usize;
        let channels = movie.audio_channels as usize;
        let tolerance = (movie.tick_seconds * rate as f64).ceil() as usize + 2;
        // Use segment frame numbers throughout. Negative delay skips sound
        // before the first picture and keeps later sourceIn cuts aligned.
        let limit = (movie.duration * rate as f64).ceil() as usize;
        let capture = windows.capture(rate, channels, -movie.video_start, 0, Some(limit), budget)?;
        let mut scratch = Vec::new();
        if visitor.is_some() {
            scratch.try_reserve_exact(8192 * channels * 2).map_err(|_| "Movie audio block allocation failed")?;
        }
        Ok(Self {
            movie, rate, channels, tolerance, limit, previous: None, pcm_frames: 0, capture,
            visitor, scratch,
        })
    }

    fn block(
        &mut self,
        frames: usize,
        current: &impl Fn() -> bool,
        mut write: impl FnMut(Range<usize>, &mut Vec<u8>),
    ) -> Result<(), String> {
        if let Some(visitor) = self.visitor.as_mut() {
            let available = frames.min(self.limit.saturating_sub(self.capture.raw_frames));
            for start in (0..available).step_by(8192) {
                if !current() { return Err("Movie audio decode cancelled".into()); }
                let end = (start + 8192).min(available);
                self.scratch.clear();
                write(start..end, &mut self.scratch);
                if self.scratch.len() != (end - start) * self.channels * 2 {
                    return Err("Misaligned movie PCM block".into());
                }
                visitor(&self.scratch)?;
            }
        }
        self.capture.append(frames, write)
    }

    fn append(
        &mut self,
        at: f64,
        laced: bool,
        frames: usize,
        current: &impl Fn() -> bool,
        write: impl FnMut(Range<usize>, &mut Vec<u8>),
    ) -> Result<(), String> {
        if !current() { return Err("Movie audio decode cancelled".into()); }
        let slip = self.tolerance as f64 / self.rate as f64;
        if !(-slip..=self.movie.duration + slip).contains(&at)
            || frames == 0 || self.previous.is_some_and(|previous| at < previous)
        {
            return Err("Invalid or reversed movie audio clock".into());
        }
        let expected = self.capture.raw_frames;
        let announced = (at.max(0.) * self.rate as f64).round() as usize;
        // Blocks without an explicit lace duration share one timestamp.
        // Otherwise tolerate a single tick of clock quantization, without
        // stretching packets to chase rounding drift or erasing real gaps.
        let start = if self.previous == Some(at) && laced {
            expected
        } else if self.previous.is_none() || announced > expected + self.tolerance {
            announced
        } else if announced + self.tolerance >= expected {
            expected
        } else {
            return Err("Overlapping movie audio packets".into());
        };
        // A final untrimmed Vorbis overlap can straddle the movie boundary.
        // The retained sample windows stop at the declared end.
        let extra = if self.movie.audio == Some("Vorbis") { 4096 } else { 0 };
        if start.checked_add(frames).is_none_or(|n| n > self.limit + self.tolerance + extra) {
            return Err("Soundtrack extends beyond the reviewed movie".into());
        }
        let stride = self.channels * 2;
        while self.capture.raw_frames < start {
            if !current() { return Err("Movie audio decode cancelled".into()); }
            let gap = (start - self.capture.raw_frames).min(65536);
            self.block(gap, current, |range, samples| {
                samples.resize(samples.len() + range.len() * stride, 0);
            })?;
        }
        self.block(frames, current, write)?;
        self.previous = Some(at);
        self.pcm_frames = self.pcm_frames.checked_add(frames).ok_or("Movie sample count overflow")?;
        Ok(())
    }

    fn finish(self) -> Result<Decoded, String> {
        if self.pcm_frames == 0 { return Err("Movie audio track is empty".into()); }
        if self.movie.audio == Some("Opus") {
            let end = self.movie.opus_end.ok_or("Missing Opus end time")?;
            let final_position = self.capture.raw_frames as f64 / self.rate as f64;
            // A decoder that retains pre-skip or trailing discard padding
            // must not silently shift the mix or extend the source range.
            if self.pcm_frames != self.movie.opus_frames || !end.is_finite()
                || (final_position - end).abs() > self.tolerance as f64 / self.rate as f64
            {
                return Err("Windows Opus output disagrees with the reviewed sample count or padding".into());
            }
        }
        Ok(self.capture.finish(self.rate, self.channels, -self.movie.video_start))
    }
}

fn windows_error(error: windows::core::Error) -> String {
    format!("Windows could not decode the reviewed Opus soundtrack ({})", error.code())
}

// Some decoders consume the Opus pre-skip and Matroska discard padding.
// Others expose raw leading or trailing samples. Remove only a leading
// interval proven by the timestamp, and only the exact declared tail.
#[derive(Default)]
struct OpusTrim {
    previous: Option<i64>,
    skip: usize,
    trailing: usize,
    // Some Windows decoders trim the first packet but keep subsequent
    // timestamps on the coded packet clock. Never infer this from gaps alone.
    coded_offset: Option<f64>,
}
impl OpusTrim {
    fn range(
        &mut self,
        clock: &Clock<'_, '_>,
        stamp: i64,
        origin: i64,
        frames: usize,
    ) -> Result<(f64, Range<usize>), String> {
        let movie = clock.movie;
        let relative = stamp.checked_sub(origin).ok_or("Invalid Opus timestamp")?;
        let seconds = movie.video_start + relative as f64 / 10_000_000.;
        let slip = clock.tolerance as f64 / clock.rate as f64;
        if self.previous.is_some_and(|last| stamp <= last) {
            return Err("Windows returned non-increasing Opus times".into());
        }
        if self.previous.is_none() && (seconds - movie.audio_start).abs() > slip {
            if (seconds + movie.audio_delay - movie.audio_start).abs() > slip {
                return Err("Windows Opus start time disagrees with the video clock".into());
            }
            self.skip = (movie.audio_delay * clock.rate as f64).round() as usize;
        }
        self.previous = Some(stamp);
        let skip = frames.min(self.skip);
        self.skip -= skip;
        let keep = (frames - skip).min(movie.opus_frames.saturating_sub(clock.pcm_frames));
        self.trailing += frames - skip - keep;
        if self.trailing > movie.opus_padding {
            return Err("Windows returned extra Opus audio after the final packet".into());
        }
        if self.coded_offset.is_none() && clock.pcm_frames > 0 {
            self.coded_offset = Some(opus_timestamp_offset(
                movie.opus_transition, clock.pcm_frames, seconds, movie.audio_delay, slip,
            ));
        }
        let at = seconds - self.coded_offset.unwrap_or_default() + skip as f64 / clock.rate as f64;
        if keep > 0 && clock.previous.is_none() && (at - movie.audio_start).abs() > slip {
            return Err("Windows Opus priming does not match the movie clock".into());
        }
        Ok((at, skip..skip + keep))
    }
}

fn opus_timestamp_offset(
    transition: Option<(usize, f64)>,
    decoded: usize,
    seconds: f64,
    delay: f64,
    tolerance: f64,
) -> f64 {
    if let Some((first_frames, second_time)) = transition {
        let coded_error = (seconds - second_time).abs();
        let trimmed_error = (seconds - (second_time - delay)).abs();
        if first_frames == decoded && coded_error <= tolerance && trimmed_error > tolerance {
            return delay;
        }
    }
    0.
}

#[cfg(test)]
#[test]
fn opus_clock_only_offsets_confirmed_coded_timestamps() {
    let offset = |count, stamp| opus_timestamp_offset(Some((648, 0.021)), count, stamp, 0.0065, 0.0011);
    assert_eq!(offset(648, 0.021), 0.0065);
    assert_eq!(offset(648, 0.0145), 0.);
    assert_eq!(offset(960, 0.021), 0.);
    assert_eq!(offset(648, 0.041), 0.);
    // Subtract only the declared pre-skip, preserving an authored 100ms gap.
    assert_eq!(opus_timestamp_offset(Some((648, 0.121)), 648, 0.121, 0.0065, 0.0011), 0.0065);
}

fn opus(
    bytes: &[u8],
    clock: &mut Clock<'_, '_>,
    origin_100ns: i64,
    current: &impl Fn() -> bool,
) -> Result<(), String> {
    let movie = clock.movie;
    if movie.audio_rate != 48000 || movie.opus_frames == 0 || movie.opus_end.is_none() {
        return Err("Invalid reviewed Opus clock".into());
    }
    let (mut requests, callback) = footage::asynchronous::Requests::new()?;
    let reader = footage::reader_for_movie(bytes, movie.webm, current, &callback)?;
    let track = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    let stride = clock.channels * 2;
    let mut trim = OpusTrim::default();
    // SAFETY: the reader is scoped to this MTA and the supplied local bytes.
    // Check every media type and buffer length before accessing PCM. Release
    // the buffer lock before invoking any callbacks or processing clock gaps.
    unsafe {
        let native = reader.GetNativeMediaType(track, 0).map_err(windows_error)?;
        if native.GetGUID(&MF_MT_MAJOR_TYPE).map_err(windows_error)? != MFMediaType_Audio
            || native.GetGUID(&MF_MT_SUBTYPE).map_err(windows_error)? != OPUS
            || native.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).map_err(windows_error)? != movie.audio_channels
            || native.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).map_err(windows_error)? != movie.audio_rate
        {
            return Err("Windows audio stream disagrees with the reviewed Opus track".into());
        }
        reader.SetStreamSelection(track, true).map_err(windows_error)?;
        let output = pcm(movie.audio_channels, movie.audio_rate).map_err(windows_error)?;
        reader.SetCurrentMediaType(track, None, &output).map_err(windows_error)?;
        let actual = reader.GetCurrentMediaType(track).map_err(windows_error)?;
        if actual.GetGUID(&MF_MT_MAJOR_TYPE).map_err(windows_error)? != MFMediaType_Audio
            || actual.GetGUID(&MF_MT_SUBTYPE).map_err(windows_error)? != MFAudioFormat_PCM
            || actual.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).map_err(windows_error)? != movie.audio_channels
            || actual.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).map_err(windows_error)? != movie.audio_rate
            || actual.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).map_err(windows_error)? != 16
            || actual.GetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT).map_err(windows_error)? as usize != stride
        {
            return Err("Windows Opus decoder returned an unsupported PCM format".into());
        }
        for _ in 0..2_000_000 {
            if !current() { return Err("Windows Opus decode stopped".into()); }
            let reply = requests.pcm(&reader, stride, 1024 * 1024, current)?;
            let (flags, at) = (reply.flags, reply.at);
            if let Some((_, packet)) = reply.sample {
                let (seconds, retained) = trim.range(clock, at, origin_100ns, packet.len() / stride)?;
                if !retained.is_empty() {
                    let block = &packet[retained.start * stride..retained.end * stride];
                    clock.append(seconds, false, retained.len(), current, |range, samples| {
                        samples.extend_from_slice(&block[range.start * stride..range.end * stride]);
                    })?;
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                if trim.skip != 0 || (trim.trailing != 0 && trim.trailing != movie.opus_padding) {
                    return Err("Windows Opus padding does not match the reviewed track".into());
                }
                return Ok(());
            }
        }
    }
    Err("Opus soundtrack exceeded the packet limit".into())
}

pub(super) fn decode(
    bytes: &[u8],
    movie: &Movie,
    origin_100ns: i64,
    windows: &Windows,
    budget: usize,
    current: &impl Fn() -> bool,
    visitor: Option<Visitor<'_>>,
) -> Result<Decoded, String> {
    if bytes.len() > 64 * 1024 * 1024 || !current() {
        return Err("Movie exceeds the size limit or audio preparation was cancelled".into());
    }
    let mut clock = Clock::new(movie, windows, budget, visitor)?;
    match movie.audio {
        Some("Vorbis") => {
            let pcm = |v: f32| ((v * 32768.).round().clamp(-32768., 32767.) as i16).to_le_bytes();
            vorbis::Audio::visit_movie(bytes, movie, current, |at, laced, left, right| {
                clock.append(at, laced, left.len(), current, |range, samples| {
                    for i in range {
                        samples.extend_from_slice(&pcm(left[i]));
                        if let Some(right) = right {
                            samples.extend_from_slice(&pcm(right[i]));
                        }
                    }
                })
            })?;
        }
        Some("Opus") => opus(bytes, &mut clock, origin_100ns, current)?,
        Some(_) => return Err("Unsupported Matroska soundtrack codec".into()),
        None => return Err("The selected movie has no audio track".into()),
    }
    if !current() { return Err("Movie audio preparation stopped".into()); }
    clock.finish()
}
