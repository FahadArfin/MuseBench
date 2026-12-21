//! Stream Vorbis or consume verified Opus blocks from the same held managed asset.
use super::super::super::{aac::vorbis::Audio, movie_opus};
use super::*;
use std::{
    io::{self, Read, Seek, SeekFrom},
    os::windows::fs::FileExt,
};
use symphonia::core::io::MediaSource;

#[path = "work_waveform_downsample.rs"]
mod downsample;

struct HeldSource {
    file: Arc<File>,
    len: u64,
    pos: u64,
    remaining: u64,
    revoked: Arc<AtomicBool>,
}

impl HeldSource {
    fn check(&self) -> io::Result<()> {
        if self.revoked.load(Ordering::Acquire) {
            return Err(io::Error::other("Waveform read cancelled"));
        }
        Ok(())
    }
}

fn bounded_read_len(available: usize, remaining: u64) -> usize {
    available.min(32768).min(remaining.min(32768) as usize)
}

impl Read for HeldSource {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        let n = bounded_read_len(out.len(), self.len - self.pos);
        if n == 0 {
            return Ok(0);
        }
        if self.remaining < n as u64 {
            return Err(io::Error::other("Waveform read limit"));
        }
        let read = self.file.seek_read(&mut out[..n], self.pos)?;
        if read == 0 {
            return Err(io::Error::other("Waveform source changed"));
        }
        self.remaining -= read as u64;
        self.pos += read as u64;
        Ok(read)
    }
}

impl Seek for HeldSource {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.check()?;
        let next = match from {
            SeekFrom::Start(pos) => Some(pos),
            SeekFrom::Current(delta) => self.pos.checked_add_signed(delta),
            SeekFrom::End(delta) => self.len.checked_add_signed(delta),
        };
        self.pos = next
            .filter(|pos| *pos <= self.len)
            .ok_or_else(|| io::Error::other("Invalid waveform seek"))?;
        Ok(self.pos)
    }
}

impl MediaSource for HeldSource {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

pub(super) fn decode(
    file: Arc<File>,
    len: u64,
    media: &str,
    recipe: Recipe,
    revoked: Arc<AtomicBool>,
    deadline: Instant,
    current: &impl Fn() -> bool,
) -> Result<Decoded, String> {
    if !current()
        || file
            .metadata()
            .map_err(|_| "Waveform identity unavailable")?
            .len()
            != len
    {
        return Err("Invalid waveform source or cancelled".into());
    }
    let held = HeldSource {
        file: file.clone(),
        len,
        pos: 0,
        remaining: 4 * 1024 * 1024 * 1024,
        revoked,
    };
    match Audio::open(held, media, current) {
        Ok(mut audio) => {
            let mut wave = Samples::new(audio.rate, audio.channels as u32, audio.duration, recipe)?;
            let truncated = audio.visit(wave.input_limit, current, |left, right| {
                wave.append(left.iter().enumerate().map(|(i, &sample)| {
                    (sample, right.map(|r| r[i]))
                }))
            })?;
            wave.finish(truncated, current)
        }
        Err(error) if movie_opus::eligible(media, len) && current() => {
            let track = movie_opus::Track::fallback(&file, len, media, current, error)?;
            let movie = track.movie;
            let mut wave = Samples::new(movie.audio_rate, movie.audio_channels, movie.duration, recipe)?;
            let stride = 2 * movie.audio_channels as usize;
            let pcm = |bytes: &[u8]| f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32768.;
            let mut total = 0usize;
            track.visit(deadline, current, |block| {
                let frames = block.chunks_exact(stride);
                if !frames.remainder().is_empty() {
                    return Err("Misaligned Opus waveform samples".into());
                }
                let take = wave.input_limit.saturating_sub(total);
                total = total.checked_add(frames.len()).ok_or("Opus sample count overflow")?;
                // Continue validating through EOS after the visible portion fills.
                // No more samples enter the filter or output beyond the cap.
                if take > 0 {
                    wave.append(frames.take(take).map(|frame| {
                        (pcm(frame), (stride == 4).then(|| pcm(&frame[2..])))
                    }))?;
                }
                Ok(())
            })?;
            let truncated = total > wave.input_limit;
            wave.finish(truncated, current)
        }
        Err(error) => Err(error),
    }
}

/// Preserve the two inspector recipes for either decoder, with at most one
/// packet and the low-pass history retained alongside the bounded output.
struct Samples {
    recipe: Recipe,
    out_rate: u32,
    channels: u32,
    duration: f64,
    input_limit: usize,
    output: Vec<f32>,
    filter: Option<downsample::Filter>,
}

impl Samples {
    fn new(rate: u32, channels: u32, duration: f64, recipe: Recipe) -> Result<Self, String> {
        let managed = recipe == Recipe::ManagedMono;
        let out_rate = if managed { 8000 } else { rate };
        let limit = (MAX_SECONDS * out_rate as usize).min(MAX_DECODED_BYTES / 4);
        let mut output = Vec::new();
        output
            .try_reserve_exact(limit.min(((duration + 1.) * f64::from(out_rate)).ceil() as usize))
            .map_err(|_| "Waveform allocation failed")?;
        let filter = (managed && rate > 8000).then(|| downsample::Filter::new(rate));
        let input_limit = if managed { MAX_SECONDS * rate as usize } else { limit };
        Ok(Self { recipe, out_rate, channels, duration, input_limit, output, filter })
    }

    fn append(&mut self, frames: impl Iterator<Item = (f32, Option<f32>)>) -> Result<(), String> {
        for (sample, right) in frames {
            let x = if self.recipe == Recipe::ManagedMono {
                right.map_or(sample, |r| (sample + r) * std::f32::consts::FRAC_1_SQRT_2)
            } else {
                sample
            };
            if !x.is_finite() {
                return Err("Invalid waveform sample".into());
            }
            if let Some(filter) = &mut self.filter {
                filter.push(x);
            } else {
                self.output.push(x);
            }
        }
        if let Some(filter) = &mut self.filter {
            filter.drain(&mut self.output, false);
        }
        Ok(())
    }

    fn finish(mut self, truncated: bool, current: &impl Fn() -> bool) -> Result<Decoded, String> {
        if let Some(filter) = &mut self.filter {
            filter.drain(&mut self.output, true);
        }
        Decoded::pool(
            &self.output, self.out_rate, self.channels, self.recipe, self.duration, truncated, current,
        )
    }
}

#[cfg(test)]
mod range_tests {
    use super::bounded_read_len;

    #[::core::prelude::v1::test]
    fn waveform_read_length_bounds_before_narrowing() {
        assert_eq!(bounded_read_len(32768, 1u64 << 32), 32768);
        assert_eq!(bounded_read_len(32768, u64::MAX), 32768);
        assert_eq!(bounded_read_len(32768, 0), 0);
        assert_eq!(bounded_read_len(7, 3), 3);
    }
}
