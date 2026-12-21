//! Shared bounded Vorbis packet loop. The reader owns either a held file
//! for waveforms or a bounded copy of the selected import for playback.
use symphonia::{
    core::{
        audio::{AudioBufferRef, Signal},
        codecs::{Decoder, DecoderOptions, CODEC_TYPE_VORBIS},
        errors::Error,
        formats::{FormatOptions, FormatReader},
        io::{MediaSource, MediaSourceStream},
    },
    default::{
        codecs::VorbisDecoder,
        formats::{MkvReader, OggReader},
    },
};
pub(crate) struct Audio {
    reader: Box<dyn FormatReader>,
    decoder: VorbisDecoder,
    id: u32,
    ogg: bool,
    tick_seconds: f64,
    pub(crate) rate: u32,
    pub(crate) channels: usize,
    pub(crate) duration: f64,
}
impl Audio {
    pub(crate) fn open(
        mut held: impl MediaSource + 'static,
        media: &str,
        current: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        if !current() {
            return Err("Vorbis read cancelled".into());
        }
        let mut signature = [0; 4];
        held.read_exact(&mut signature)
            .map_err(|_| "Missing waveform signature")?;
        if !current() {
            return Err("Vorbis read cancelled".into());
        }
        held.rewind().map_err(|_| "Waveform read cancelled")?;
        if !current() {
            return Err("Vorbis read cancelled".into());
        }
        let stream = MediaSourceStream::new(Box::new(held), Default::default());
        let options = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };
        let ogg = media == "audio/ogg";
        let reader: Box<dyn FormatReader> = match (media, signature) {
            ("audio/ogg", [b'O', b'g', b'g', b'S']) => Box::new(
                OggReader::try_new(stream, &options).map_err(|_| "Invalid Ogg Vorbis stream")?,
            ),
            ("video/webm" | "video/x-matroska", [0x1a, 0x45, 0xdf, 0xa3]) => {
                let mkv =
                    MkvReader::try_new(stream, &options).map_err(|_| "Invalid Matroska stream")?;
                if !mkv.matches_video_mime(media == "video/webm") {
                    return Err("Waveform container and video type disagree".into());
                }
                Box::new(mkv)
            }
            _ => return Err("Unexpected waveform signature".into()),
        };
        let mut audio = reader
            .tracks()
            .iter()
            .filter(|t| t.codec_params.sample_rate.is_some());
        let track = audio.next().ok_or("No Vorbis soundtrack")?;
        let id = track.id;
        let params = &track.codec_params;
        if audio.next().is_some() || params.codec != CODEC_TYPE_VORBIS {
            return Err("Waveform requires one Vorbis soundtrack".into());
        }
        let rate = params
            .sample_rate
            .filter(|rate| (8000..=192000).contains(rate))
            .ok_or("Invalid Vorbis rate")?;
        let channels = params
            .channels
            .or_else(|| params.channel_layout.map(|layout| layout.into_channels()))
            .map(|ch| ch.count())
            .filter(|count| (1..=2).contains(count))
            .ok_or("Vorbis waveform requires mono or stereo")?;
        // Validate both the container and the codec header before allocating decoder state.
        let header = params
            .extra_data
            .as_deref()
            .filter(|data| (37..=1024 * 1024).contains(&data.len()))
            .ok_or("Missing or oversized Vorbis headers")?;
        if !header.starts_with(b"\x01vorbis")
            || &header[30..37] != b"\x05vorbis"
            || header[11] as usize != channels
            || header[12..16] != rate.to_le_bytes()
        {
            return Err("Invalid Vorbis stream parameters".into());
        }
        let tb = params.time_base.ok_or("Missing waveform time base")?;
        let tick_seconds = f64::from(tb.numer) / f64::from(tb.denom);
        let duration = params.n_frames.ok_or("Missing waveform duration")? as f64
            * f64::from(tb.numer)
            / f64::from(tb.denom);
        if !duration.is_finite() || duration <= 0. || duration > 7200. || !current() {
            return Err("Waveform source exceeds two hours or was cancelled".into());
        }
        let decoder = VorbisDecoder::try_new(params, &DecoderOptions::default())
            .map_err(|_| "Invalid Vorbis setup")?;

        Ok(Self {
            reader,
            decoder,
            id,
            ogg,
            tick_seconds,
            rate,
            channels,
            duration,
        })
    }
    pub(crate) fn visit(
        &mut self,
        input_limit: usize,
        current: &impl Fn() -> bool,
        mut push: impl FnMut(&[f32], Option<&[f32]>) -> Result<(), String>,
    ) -> Result<bool, String> {
        self.visit_timed(input_limit, current, |_, l, r| push(l, r))
    }
    fn visit_timed(
        &mut self,
        input_limit: usize,
        current: &impl Fn() -> bool,
        mut push: impl FnMut(u64, &[f32], Option<&[f32]>) -> Result<(), String>,
    ) -> Result<bool, String> {
        self.visit_packets(input_limit, current, |timestamp, _, left, right| {
            if left.is_empty() { Ok(()) } else { push(timestamp, left, right) }
        })
    }
    fn visit_packets(
        &mut self,
        input_limit: usize,
        current: &impl Fn() -> bool,
        mut push: impl FnMut(u64, u64, &[f32], Option<&[f32]>) -> Result<(), String>,
    ) -> Result<bool, String> {
        let (rate, channels, duration, id, ogg) =
            (self.rate, self.channels, self.duration, self.id, self.ogg);
        let reader = &mut self.reader;
        let decoder = &mut self.decoder;
        if input_limit == 0 {
            return Err("Invalid audio sample budget".into());
        }
        let mut total = 0usize;
        let mut packets = 0usize;
        // Ogg's terminal granule is sample-accurate. Matroska duration may include video
        // and codec preroll, so its final audio frame carries the exact discard count.
        let declared = (duration * f64::from(rate)).round() as usize;
        let mut truncated = false;
        loop {
            packets += 1;
            if !current() || packets > 2_000_000 {
                return Err("Waveform cancelled or packet limit exceeded".into());
            }
            let packet = match reader.next_packet() {
                Ok(p) => p,
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(_) => return Err("Invalid Vorbis container data".into()),
            };
            if packet.track_id() != id {
                continue;
            }
            if packet.data.len() > 1024 * 1024 {
                return Err("Vorbis waveform packet too large".into());
            }
            let AudioBufferRef::F32(pcm) = decoder
                .decode(&packet)
                .map_err(|_| "Invalid Vorbis audio data")?
            else {
                return Err("Invalid Vorbis sample format".into());
            };
            if pcm.spec().rate != rate
                || pcm.spec().channels.count() != channels
                || pcm.frames() > 4096
            {
                return Err("Vorbis stream format changed".into());
            }
            // The gapless decoder already trims the final packet. Do not hide
            // extra complete packets past the container's last granule.
            if ogg && total >= declared && pcm.frames() != 0 {
                return Err("Unexpected audio after the last Ogg sample".into());
            }
            let available = if ogg {
                declared.saturating_sub(total)
            } else {
                usize::MAX
            };
            let n = pcm.frames().min(available).min(input_limit - total);
            total += n;
            if total > declared.saturating_add(rate as usize / 4) {
                return Err("Vorbis duration disagrees with the container".into());
            }

            if n > 0 {
                let left = &pcm.chan(0)[..n];
                let right = (channels == 2).then(|| &pcm.chan(1)[..n]);
                if left
                    .iter()
                    .chain(right.unwrap_or_default())
                    .any(|sample| !sample.is_finite())
                {
                    return Err("Invalid Vorbis sample".into());
                }
                push(packet.ts(), packet.dur(), left, right)?;
            } else {
                // The first overlap packet can be silent. Count it when
                // matching the independently parsed Matroska block table.
                push(packet.ts(), packet.dur(), &[], None)?;
            }
            if total == input_limit {
                truncated = declared > total || n < pcm.frames().min(available);
                break;
            }
        }
        if ogg && !truncated && total != declared {
            return Err("Incomplete Ogg Vorbis waveform".into());
        }

        if total == 0 {
            return Err("Empty Vorbis stream".into());
        }
        Ok(truncated)
    }
    pub(super) fn visit_movie(
        bytes: &[u8],
        movie: &super::super::matroska::Movie,
        current: &impl Fn() -> bool,
        mut push: impl FnMut(f64, bool, &[f32], Option<&[f32]>) -> Result<(), String>,
    ) -> Result<(), String> {
        if movie.audio != Some("Vorbis") || bytes.len() > 64 * 1024 * 1024 || !current() {
            return Err("Invalid or cancelled Matroska Vorbis source".into());
        }
        let mut owned = Vec::new();
        owned.try_reserve_exact(bytes.len()).map_err(|_| "Movie audio allocation failed")?;
        for part in bytes.chunks(1024 * 1024) {
            if !current() { return Err("Movie audio preparation stopped".into()); }
            owned.extend_from_slice(part);
        }
        let media = if movie.webm { "video/webm" } else { "video/x-matroska" };
        let mut audio = Self::open(std::io::Cursor::new(owned), media, current)?;
        let tick = audio.tick_seconds;
        if audio.rate != movie.audio_rate || audio.channels != movie.audio_channels as usize
            || (tick - movie.tick_seconds).abs() > 1e-12
            || (audio.duration - movie.duration).abs() > tick + 1e-9
            || movie.audio_delay != 0.
        {
            return Err("Vorbis metadata disagrees with the reviewed movie".into());
        }
        let limit = ((movie.duration + 0.25 + tick) * f64::from(audio.rate)).ceil() as usize + 1;
        let mut packets = 0usize;
        let truncated = audio.visit_packets(limit, current, |ts, duration, left, right| {
            let at = ts as f64 * tick;
            if packets == 0 && (at - movie.audio_start).abs() > 1e-9
                || packets >= movie.audio_packets || at > movie.duration + tick
            {
                return Err("Vorbis packet timing disagrees with the movie".into());
            }
            packets += 1;
            if left.is_empty() { return Ok(()); }
            // A laced block without a per-frame duration uses one timestamp
            // for several consecutive packets. Only that form can repeat.
            push(at, duration == 0, left, right)
        })?;
        if truncated || packets != movie.audio_packets || !current() {
            return Err("Incomplete or cancelled Matroska Vorbis soundtrack".into());
        }
        Ok(())
    }
    /// Retain Matroska's audio clock, including initial silence and gaps.
    /// The decoder removes codec discard padding before handing us samples.
    pub(crate) fn extract_pcm(
        file: std::fs::File, media: &str, current: &impl Fn() -> bool,
    ) -> Result<(Vec<u8>, u32, u16), String> {
        if !matches!(media, "video/webm" | "video/x-matroska") {
            return Err("Choose a WebM or Matroska recording".into());
        }
        let mut audio = Self::open(file, media, current)?;
        let rate = audio.rate;
        let channels = audio.channels;
        let samples_per_tick = audio.tick_seconds * f64::from(rate);
        if !samples_per_tick.is_finite() || !(0.0..=0.05).contains(&audio.tick_seconds) {
            return Err("Unsupported soundtrack timebase".into());
        }
        let tolerance = samples_per_tick.ceil() as usize + 2;
        let stride = 2 * channels;
        let limit = (64 * 1024 * 1024 - 44) / stride;
        let mut data = Vec::new();
        let mut previous = None;
        let quantize = |sample: f32| ((sample * 32768.).round().clamp(-32768., 32767.) as i16).to_le_bytes();
        audio.visit_timed(limit + 1, current, |timestamp, left, right| {
            let at = (timestamp as f64 * samples_per_tick).round() as usize;
            let written = data.len() / stride;
            if previous.is_some_and(|last| timestamp < last)
                || at.saturating_add(tolerance) < written {
                return Err("Ambiguous soundtrack packet timing".into());
            }
            previous = Some(timestamp);
            // Quantized Matroska clocks can wobble by a tick. Only pad
            // actual holes, never resample to follow that rounding.
            let start = if written == 0 || at > written + tolerance { at } else { written };
            let end = start.checked_add(left.len()).filter(|&n| n <= limit)
                .ok_or("Decoded WAV exceeds 64 MiB")?;
            if end * stride > data.capacity() {
                let reserve = (end * stride).max(data.capacity().saturating_mul(2))
                    .max(65536).min(limit * stride);
                data.try_reserve_exact(reserve - data.len()).map_err(|_| "Soundtrack allocation failed")?;
            }
            data.resize(start * stride, 0);
            for (i, &sample) in left.iter().enumerate() {
                data.extend_from_slice(&quantize(sample));
                if let Some(r) = right { data.extend_from_slice(&quantize(r[i])); }
            }
            Ok(())
        })?;
        if data.is_empty() || !current() { return Err("No usable soundtrack".into()); }
        Ok((data, rate, channels as u16))
    }
    fn from_ogg(bytes: &[u8], current: &impl Fn() -> bool) -> Result<Self, String> {
        if bytes.len() > 64 * 1024 * 1024 || !bytes.starts_with(b"OggS") || !current() {
            return Err("Invalid or cancelled Ogg source".into());
        }
        Self::open(std::io::Cursor::new(bytes.to_owned()), "audio/ogg", current)
    }
    pub(crate) fn probe(bytes: &[u8], current: &impl Fn() -> bool) -> Result<f64, String> {
        let mut audio = Self::from_ogg(bytes, current)?;
        audio.visit(4096, current, |_, _| Ok(()))?;
        Ok(audio.duration)
    }
    #[cfg(test)]
    pub(crate) fn soundtrack(
        bytes: &[u8],
        budget: usize,
        current: &impl Fn() -> bool,
    ) -> Result<super::Decoded, String> {
        let mut request = super::pcm_windows::Windows::default();
        request.add(0., 7200.)?;
        Self::soundtrack_for(bytes, &request, budget, current)
    }
    pub(crate) fn soundtrack_for(
        bytes: &[u8],
        windows: &super::pcm_windows::Windows,
        budget: usize,
        current: &impl Fn() -> bool,
    ) -> Result<super::Decoded, String> {
        let mut audio = Self::from_ogg(bytes, current)?;
        let count = (audio.duration * f64::from(audio.rate)).round() as usize;
        let mut capture = windows.capture(audio.rate as usize, audio.channels, 0., 0, Some(count), budget)?;
        let pcm = |v: f32| ((v * 32768.).round().clamp(-32768., 32767.) as i16).to_le_bytes();
        // Read through EOS so incomplete inputs cannot produce a successful export.
        let truncated = audio.visit(count + 1, current, |left, right| {
            capture.append(left.len(), |range, samples| {
                for i in range {
                    samples.extend_from_slice(&pcm(left[i]));
                    if let Some(r) = right {
                        samples.extend_from_slice(&pcm(r[i]));
                    }
                }
            })
        })?;
        if truncated || capture.raw_frames != count {
            return Err("Ogg soundtrack duration mismatch".into());
        }
        Ok(capture.finish(audio.rate as usize, audio.channels, 0.))
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use std::{cell::Cell, io::{Cursor, Read, Seek, SeekFrom}};

    struct Fixture(Cursor<Vec<u8>>);
    impl Read for Fixture {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> { self.0.read(buf) }
    }
    impl Seek for Fixture {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> { self.0.seek(pos) }
    }
    impl MediaSource for Fixture {
        fn is_seekable(&self) -> bool { true }
        fn byte_len(&self) -> Option<u64> { Some(self.0.get_ref().len() as u64) }
    }

    #[::core::prelude::v1::test]
    fn cancellation_after_signature_stops_before_container_probe() {
        let calls = Cell::new(0);
        let current = || { let n = calls.get(); calls.set(n + 1); n == 0 };
        let result = Audio::open(Fixture(Cursor::new(b"OggS".to_vec())), "audio/ogg", &current);
        assert!(matches!(result, Err(ref message) if message == "Vorbis read cancelled"));
        assert_eq!(calls.get(), 2);
    }
}
