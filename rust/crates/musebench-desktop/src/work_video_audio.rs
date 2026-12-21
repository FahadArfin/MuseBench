//! Mix the selected clips at the output rate, sharing decoded ranges between reused assets.
use super::aac::pcm_windows::{Layout, Windows};
use super::footage::movies::Movies;
use musebench_core::work::{document_print::source::Saved, video_export::Plan};
use serde_json::Value;
use std::{borrow::Cow, collections::BTreeMap, sync::Arc, time::Instant};
#[path = "work_video_audio_clock.rs"]
mod clock;
use clock::{Clock, Duck, Intervals, units};
#[path = "work_video_stretch.rs"]
mod stretch;
pub(super) const RATE: usize = 48000;
pub(super) struct Wave<'a> {
    data: Cow<'a, [u8]>,
    layout: Option<Layout>,
    delay: f64,
    pub(super) channels: usize,
    pub(super) rate: usize,
    bits: u16,
    float: bool,
}
impl<'a> Wave<'a> {
    fn charge_preview_copy(&self, budget: &mut usize) -> Result<(), String> {
        if let Cow::Borrowed(bytes) = &self.data {
            *budget = budget.checked_sub(bytes.len())
                .ok_or("Preview sound exceeds the audio budget")?;
        }
        Ok(())
    }

    fn decoded(decoded: super::aac::Decoded, budget: &mut usize) -> Result<Self, String> {
        // Requested windows can extend past the last actual audio packet.
        // Charge retained capacity, including any unused tail allocation.
        *budget = budget
            .checked_sub(decoded.samples.capacity())
            .ok_or("Decoded sound exceeds the audio budget")?;
        Ok(Self {
            data: Cow::Owned(decoded.samples),
            layout: Some(decoded.layout),
            delay: decoded.delay,
            channels: decoded.channels,
            rate: decoded.rate,
            bits: 16,
            float: false,
        })
    }
    pub(super) fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let word = |s: &[u8]| u16::from_le_bytes(s.try_into().unwrap());
        let dword = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap());
        if bytes.len() < 12
            || &bytes[..4] != b"RIFF"
            || &bytes[8..12] != b"WAVE"
            || dword(&bytes[4..8]) as usize != bytes.len() - 8
        {
            return Err("Use a complete PCM WAVE source".into());
        }
        let mut chunks = &bytes[12..];
        let mut format = None;
        let mut data = None;
        while !chunks.is_empty() {
            if chunks.len() < 8 {
                return Err("Invalid WAVE chunk".into());
            }
            let n = dword(&chunks[4..8]) as usize;
            let end = 8usize.checked_add(n).ok_or("Truncated WAVE chunk")?;
            let c = chunks.get(8..end).ok_or("Truncated WAVE chunk")?;
            match &chunks[..4] {
                b"fmt " if format.is_none() => format = Some(c),
                b"data" if data.is_none() => data = Some(c),
                b"fmt " | b"data" => return Err("Ambiguous WAVE stream".into()),
                _ => (),
            }
            let padded_end = end.checked_add(n % 2).ok_or("Missing WAVE chunk padding")?;
            chunks = chunks
                .get(padded_end..)
                .ok_or("Missing WAVE chunk padding")?;
        }
        let f = format
            .filter(|f| f.len() >= 16)
            .ok_or("Missing PCM WAVE format")?;
        let mut encoding = word(&f[0..2]);
        let channels = word(&f[2..4]) as usize;
        let rate = dword(&f[4..8]) as usize;
        let bits = word(&f[14..16]);
        if encoding == 0xfffe {
            let g = f.get(24..40).ok_or("Missing extensible WAVE subtype")?;
            if g[2..] != [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]
                || word(&f[18..20]) != bits
            {
                return Err("Unsupported extensible WAVE sample format".into());
            }
            encoding = word(&g[..2]);
        }
        if !(1..=2).contains(&channels)
            || !(8000..=192000).contains(&rate)
            || !matches!((encoding, bits), (1, 8 | 16 | 24 | 32) | (3, 32))
        {
            return Err("Use mono or stereo PCM WAVE audio (8–192 kHz)".into());
        }
        let stride = channels * usize::from(bits / 8);
        let data = data
            .filter(|d| !d.is_empty() && d.len() % stride == 0)
            .ok_or("Invalid WAVE data length")?;
        if word(&f[12..14]) as usize != stride || dword(&f[8..12]) as usize != rate * stride {
            return Err("Invalid PCM WAVE rate or alignment".into());
        }
        Ok(Self {
            data: Cow::Borrowed(data),
            layout: None,
            delay: 0.,
            channels,
            rate,
            bits,
            float: encoding == 3,
        })
    }
    pub(super) fn len(&self) -> usize {
        self.layout.as_ref().map_or_else(
            || self.data.len() / (self.channels * usize::from(self.bits / 8)),
            |layout| layout.frames,
        )
    }
    pub(super) fn pcm(&self, i: usize, ch: usize) -> f64 {
        // Decoded layout offsets refer to compact storage, while WAV offsets
        // refer directly to the source. Silence invalid offsets in either case.
        let width = usize::from(self.bits / 8);
        if self.channels == 0 || width == 0 { return 0.; }
        let Some(n) = i.checked_mul(self.channels)
            .and_then(|n| n.checked_add(ch.min(self.channels - 1)))
            .and_then(|n| n.checked_mul(width)) else { return 0.; };
        let Some(end) = n.checked_add(width) else { return 0.; };
        let Some(s) = self.data.get(n..end) else { return 0.; };
        match (self.bits, s) {
            (8, [a]) => (f64::from(*a) - 128.) / 128.,
            (16, [a,b]) => f64::from(i16::from_le_bytes([*a,*b])) / 32768.,
            (24, [a,b,c]) => f64::from(i32::from_le_bytes([0,*a,*b,*c])) / 2147483648.,
            (32, [a,b,c,d]) if !self.float => {
                f64::from(i32::from_le_bytes([*a,*b,*c,*d])) / 2147483648.
            }
            (32, [a,b,c,d]) => {
                let v = f32::from_le_bytes([*a,*b,*c,*d]);
                if v.is_finite() { f64::from(v) } else { 0. }
            }
            _ => 0.,
        }
    }
    fn at(&self, t: f64) -> [f64; 2] {
        let index = (t - self.delay) * self.rate as f64;
        if !index.is_finite() || index < 0. || self.len() == 0 || index >= self.len() as f64 {
            return [0.; 2];
        }
        let i = index as usize;
        let next = i.saturating_add(1).min(self.len() - 1);
        let part = index.fract();
        let (i, next) = if let Some(layout) = &self.layout {
            let Some(first) = layout.offset(i) else { return [0.; 2] };
            (first, layout.offset(next).unwrap_or(first))
        } else { (i, next) };
        std::array::from_fn(|ch| self.pcm(i, ch) * (1. - part) + self.pcm(next, ch) * part)
    }
}
pub(super) fn wave_duration(bytes: &[u8]) -> Result<f64, String> {
    let wave = Wave::read(bytes)?;
    let micros = (wave.len() as u64 * 1_000_000 + wave.rate as u64 / 2) / wave.rate as u64;
    Ok(micros as f64 / 1_000_000.)
}

#[cfg(test)]
mod wave_input_tests {
    use super::Wave;

    #[::core::prelude::v1::test]
    fn rejects_oversized_chunk_without_overflow() {
        let mut bytes = b"RIFF\x0c\0\0\0WAVEdata".to_vec();
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(Wave::read(&bytes).is_err());
    }

    #[::core::prelude::v1::test]
    fn pcm_and_interpolation_reject_invalid_offsets_and_times() {
        let bytes = b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data\x02\0\0\0\x80\xff";
        let wave = Wave::read(bytes).unwrap();
        assert_eq!(wave.pcm(usize::MAX, 0), 0.);
        assert_eq!(wave.pcm(2, 0), 0.);
        assert_eq!(wave.at(f64::NAN), [0.; 2]);
        assert_eq!(wave.at(f64::INFINITY), [0.; 2]);
        assert_eq!(wave.at(-1.), [0.; 2]);
        assert!(wave.at(1. / 8000.)[0] > 0.);
    }

    #[::core::prelude::v1::test]
    fn preview_charges_borrowed_pcm_before_copying() {
        let bytes = b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data\x02\0\0\0\x80\x80";
        let wave = Wave::read(bytes).unwrap();
        let mut budget = 1;
        assert!(wave.charge_preview_copy(&mut budget).is_err());
        let mut budget = 2;
        wave.charge_preview_copy(&mut budget).unwrap();
        assert_eq!(budget, 0);
    }
}

fn reviewed_movie<'a>(
    movies: &mut BTreeMap<&'a str, super::matroska::Movie>,
    saved: &Saved,
    id: &'a str,
    end: Instant,
    active: &impl Fn() -> bool,
) -> Result<Option<super::matroska::Movie>, String> {
    if let Some(movie) = movies.get(id) {
        return Ok(Some(*movie));
    }
    let Some(asset) = saved.assets.get(id).filter(|asset| {
        matches!(asset.media_type.as_str(), "video/webm" | "video/x-matroska")
    }) else {
        return Ok(None);
    };
    if !active() || Instant::now() >= end {
        return Err("Movie audio preparation stopped".into());
    }
    let movie = super::footage::inspect(&asset.bytes, &asset.media_type)?
        .ok_or("Missing managed Matroska movie header")?;
    if !active() || Instant::now() >= end {
        return Err("Movie audio preparation stopped".into());
    }
    movies.insert(id, movie);
    Ok(Some(movie))
}

struct Stretched {
    first: usize,
    samples: Vec<[f32; 2]>,
}
struct Clip {
    stretched: Option<Stretched>,
    id: String,
    start: u64,
    end: u64,
    source: f64,
    gain: f64,
    fade_in: u64,
    fade_out: u64,
    duck: Option<Duck>,
}
pub(super) struct Mix<'a> {
    clock: Clock,
    waves: BTreeMap<String, Wave<'a>>,
    clips: Vec<Clip>,
}
impl<'a> Mix<'a> {
    pub(super) fn new(
        saved: &'a Saved,
        plan: &Plan,
        end: Instant,
        active: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        Self::build(saved, plan, end, active, false, None)
    }
    pub(super) fn with_movies(
        saved: &'a Saved, plan: &Plan, end: Instant,
        active: &impl Fn() -> bool, sources: &'a Movies,
    ) -> Result<Self, String> {
        Self::build(saved, plan, end, active, false, Some(sources))
    }
    pub(super) fn preview(
        saved: &'a Saved,
        plan: &Plan,
        end: Instant,
        active: &impl Fn() -> bool,
    ) -> Result<Mix<'static>, String> {
        Self::preview_movies(saved, plan, end, active, None)
    }
    pub(super) fn preview_movies(
        saved: &'a Saved, plan: &Plan, end: Instant,
        active: &impl Fn() -> bool, sources: Option<&'a Movies>,
    ) -> Result<Mix<'static>, String> {
        let mix = Self::build(saved, plan, end, active, true, sources)?;
        Ok(Mix {
            clock: mix.clock,
            waves: mix
                .waves
                .into_iter()
                .map(|(id, w)| {
                    (
                        id,
                        Wave {
                            data: Cow::Owned(w.data.into_owned()),
                            layout: w.layout,
                            delay: w.delay,
                            channels: w.channels,
                            rate: w.rate,
                            bits: w.bits,
                            float: w.float,
                        },
                    )
                })
                .collect(),
            clips: mix.clips,
        })
    }
    fn build(
        saved: &'a Saved,
        plan: &Plan,
        end: Instant,
        active: &impl Fn() -> bool,
        preview: bool,
        sources: Option<&'a Movies>,
    ) -> Result<Self, String> {
        let mut sample_budget = 128 * 1024 * 1024usize;
        let clock = Clock::new(plan.start, plan.end, plan.timebase)?;
        let tb = plan.timebase as f64;
        let num = |v: &Value| v.as_f64().ok_or("Invalid saved audio settings");
        let tick = |v: &Value| v.as_f64()
            .filter(|n| n.fract() == 0. && (0. ..=f64::from(i32::MAX)).contains(n))
            .map(|n| n as u64).ok_or("Invalid audio boundary");
        let mut waves = BTreeMap::new();
        let mut clips = Vec::new();
        let tracks = saved.document["data"]["tracks"]
            .as_array()
            .ok_or("Missing saved audio tracks")?;
        let mut intervals = BTreeMap::<&str, Vec<(u64, u64)>>::new();
        let mut requests = BTreeMap::<&str, Windows>::new();
        let mut movies = BTreeMap::<&str, super::matroska::Movie>::new();
        let mut iso_audio = BTreeMap::<&str, bool>::new();
        for track in tracks {
            if track["muted"] == true {
                continue;
            }
            let track_gain = num(&track["gain"])?;
            let intervals = intervals
                .entry(track["id"].as_str().ok_or("Missing audio track ID")?)
                .or_default();
            for c in track["clips"]
                .as_array()
                .ok_or("Missing audio track clips")?
            {
                let carries_audio = matches!(c["kind"].as_str(), Some("video" | "audio"));
                if c["audio"]["muted"] == true || !carries_audio { continue; }
                let audible = track_gain > 0. && num(&c["audio"]["gain"])? > 0.;
                // The preview authority deliberately omits zero-gain sources.
                // They cannot trigger a duck or request decoded sample ranges.
                if preview && !audible { continue; }
                let start = tick(&c["start"])?;
                let finish = start + tick(&c["duration"])?;
                let selected = start < plan.end && finish > plan.start;
                // A picture-only movie must not duck another track. This must
                // agree even when the preview and export load different ranges.
                let id = if selected {
                    let id = c["assetId"].as_str().ok_or("Missing audio source ID")?;
                    if let std::collections::btree_map::Entry::Vacant(entry) = iso_audio.entry(id) {
                        if let Some(movie) = sources.and_then(|files| files.get(id)) {
                            entry.insert(movie.audio);
                        } else if let Some(asset) = saved.assets.get(id).filter(|asset| {
                            matches!(asset.media_type.as_str(), "video/mp4" | "video/quicktime")
                        }) {
                            let (video, sound) = super::container::local_tracks(&asset.bytes)?;
                            if !video { return Err("Missing managed video stream".into()); }
                            entry.insert(sound);
                        }
                    }
                    if iso_audio.get(id) == Some(&false)
                        || reviewed_movie(&mut movies, saved, id, end, active)?
                        .is_some_and(|movie| movie.audio.is_none())
                    {
                        if c["kind"] == "audio" {
                            return Err("The selected movie has no audio track".into());
                        }
                        continue;
                    }
                    Some(id)
                } else {
                    None
                };
                if audible {
                    intervals.push((units(start), units(finish)));
                }
                let Some(id) = id else { continue };
                let from = plan.start.saturating_sub(start) as f64 / tb;
                let to = (plan.end.min(finish) - start) as f64 / tb;
                let source = num(&c["sourceIn"])? / tb;
                let speed = num(&c["speed"])?;
                // Pitch-preserving playback uses up to 1,920 output frames of
                // preroll, plus a frame of rounding at either timeline edge.
                let preroll = if speed == 1. { 0. } else { 1921. / RATE as f64 };
                requests.entry(id).or_default().add(
                    source + (from - preroll).max(0.) * speed,
                    source + (to + 1. / RATE as f64) * speed,
                )?;
            }
        }
        let intervals: BTreeMap<_, _> = intervals.into_iter()
            .map(|(id, spans)| (id, Arc::new(Intervals::new(spans))))
            .collect();
        for track in tracks {
            if track["muted"] == true {
                continue;
            }
            for c in track["clips"]
                .as_array()
                .ok_or("Missing audio track clips")?
            {
                if !matches!(c["kind"].as_str(), Some("video" | "audio")) {
                    continue;
                }
                let start = tick(&c["start"])?;
                let finish = start + tick(&c["duration"])?;
                if start >= plan.end || finish <= plan.start {
                    continue;
                }
                if preview
                    && (c["audio"]["muted"] == true
                        || num(&c["audio"]["gain"])? <= 0.
                        || num(&track["gain"])? <= 0.)
                {
                    continue;
                }
                if !active() || Instant::now() >= end {
                    return Err("Audio preparation stopped".into());
                }
                let id = c["assetId"].as_str().ok_or("Missing audio source ID")?;
                let original = sources.and_then(|files| files.get(id)).map(Arc::as_ref);
                let a = original.map(|movie| &movie.header)
                    .or_else(|| saved.assets.get(id))
                    .ok_or("Missing reviewed audio original")?;
                let source = num(&c["sourceIn"])? / tb;
                let muted = c["audio"]["muted"] == true;
                if !waves.contains_key(id) {
                    let wave = match a.media_type.as_str() {
                        "audio/wav" if c["kind"] == "audio" => Wave::read(&a.bytes)?,
                        "audio/ogg" if c["kind"] == "audio" => {
                            if muted {continue;}
                            let windows = requests.get(id).ok_or("Missing selected audio range")?;
                            let decoded=super::aac::vorbis::Audio::soundtrack_for(&a.bytes,windows,sample_budget,&||active() && Instant::now()<end)?;
                            Wave::decoded(decoded,&mut sample_budget)?
                        }
                        "video/webm" | "video/x-matroska" => {
                            if muted { continue; }
                            let movie = movies.get(id).ok_or("Missing reviewed Matroska source")?;
                            if movie.audio.is_none() { continue; }
                            let windows = requests.get(id).ok_or("Missing selected movie audio range")?;
                            let decoded = super::aac::decode_matroska(
                                &a.bytes, movie, windows, sample_budget, end, active,
                            )?;
                            Wave::decoded(decoded, &mut sample_budget)?
                        }
                        "video/mp4" | "video/quicktime" | "audio/mp4" | "audio/mpeg"
                        | "audio/aac" => {
                            let input =
                                if matches!(a.media_type.as_str(), "audio/mpeg" | "audio/aac") {
                                    if c["kind"] != "audio" {
                                        return Err(
                                            "A soundtrack cannot be used as a video stream".into(),
                                        );
                                    }
                                    super::aac::Input::elementary(
                                        &a.bytes,
                                        a.media_type == "audio/aac",
                                        &|| active() && Instant::now() < end,
                                    )?
                                } else {
                                    let (video, sound) = super::container::local_tracks(&a.bytes)?;
                                    if video != (a.media_type != "audio/mp4")
                                        || (c["kind"] == "video" && !video)
                                    {
                                        return Err(
                                            "Movie streams do not match the saved media type"
                                                .into(),
                                        );
                                    }
                                    if !sound {
                                        if c["kind"] == "audio" {
                                            return Err(
                                                "The selected audio clip has no audio stream"
                                                    .into(),
                                            );
                                        }
                                        continue;
                                    }
                                    super::aac::Input::Movie { video }
                                };
                            if muted {
                                continue;
                            }
                            let windows = requests.get(id).ok_or("Missing selected audio range")?;
                            let decoded = if let Some(movie) = original {
                                super::aac::decode_original(&[], Some(movie), input, windows,
                                    sample_budget, end, active)?
                            } else {
                                super::aac::decode(&a.bytes, input, windows, sample_budget, end, active)?
                            };
                            Wave::decoded(decoded,&mut sample_budget)?
                        }
                        _ => {
                            return Err(
                                "Use a supported MP4, MOV, WebM or MKV movie, AAC, gapless MP3, Ogg Vorbis or PCM WAVE soundtrack"
                                    .into(),
                            )
                        }
                    };
                    // Preview owns its inputs after this build returns. WAV
                    // data is borrowed here but copied by preview_movies.
                    if preview { wave.charge_preview_copy(&mut sample_budget)?; }
                    waves.insert(id.to_owned(), wave);
                }
                let w = &waves[id];
                let speed = num(&c["speed"])?;
                let cut_end = (plan.end.min(finish) - start) as f64 / tb;
                if c["kind"] == "audio"
                    && source + cut_end * speed > w.delay + w.len() as f64 / w.rate as f64 + 0.05
                {
                    return Err("Clip extends beyond the original audio".into());
                }
                let audio = &c["audio"];
                if audio["muted"] == true {
                    continue;
                }
                // Both preview and export apply tempo before timeline fades, gain and ducking.
                let stretched = if speed != 1. {
                    let first = clock.boundary(start);
                    let last = clock.boundary(finish);
                    if first >= last { continue; }
                    let local = clock.seconds(clock.position(first).saturating_sub(units(start)));
                    // A bounded preroll settles overlap windows after a seek, without reading before sourceIn.
                    let preroll = (local.max(0.) * RATE as f64).floor().min(1920.) as usize;
                    let from = source + (local - preroll as f64 / RATE as f64) * speed;
                    let source_end = source + cut_end * speed;
                    let source_frames = ((source_end - from).max(0.) * RATE as f64).ceil() as usize;
                    let mut pcm = stretch::render(
                        last.saturating_sub(first) + preroll,
                        speed,
                        source_frames,
                        &mut sample_budget,
                        end,
                        active,
                        |i| w.at(from + i as f64 / RATE as f64),
                    )?;
                    pcm.drain(..preroll);
                    Some(Stretched {
                        first,
                        samples: pcm,
                    })
                } else {
                    None
                };
                let fade_in = units(tick(&audio["fadeIn"])?);
                let fade_out = units(tick(&audio["fadeOut"])?);
                let duck = if let Some(d) = audio.get("ducking") {
                    let other = d["sidechainTrackId"]
                        .as_str()
                        .ok_or("Missing sidechain audio track")?;
                    Some(Duck {
                        amount: num(&d["amount"])?,
                        attack: units(tick(&d["attack"])?),
                        release: units(tick(&d["release"])?),
                        spans: intervals.get(other).cloned().unwrap_or_default(),
                    })
                } else {
                    None
                };
                clips.push(Clip {
                    stretched,
                    id: id.to_owned(),
                    start,
                    end: finish,
                    source,
                    gain: num(&audio["gain"])? * num(&track["gain"])?,
                    fade_in,
                    fade_out,
                    duck,
                });
            }
        }
        Ok(Self {
            clock,
            waves,
            clips,
        })
    }
    pub(super) fn audible(&self) -> bool {
        !self.clips.is_empty()
    }
    pub(super) fn samples(&self, i: usize, fps: u32) -> Vec<u8> {
        let first = i * RATE / fps as usize;
        let last = ((i + 1) * RATE / fps as usize).min(self.clock.total);
        let mut channels = vec![[0.; 2]; last.saturating_sub(first)];
        for c in &self.clips {
            let begin = first.max(self.clock.boundary(c.start));
            let stop = last.min(self.clock.boundary(c.end));
            if begin >= stop { continue; }
            let wave = &self.waves[&c.id];
            for j in begin..stop {
                let t = self.clock.position(j);
                let local = t - units(c.start);
                let left = units(c.end) - t;
                let mut gain = c.gain;
                if local < c.fade_in {
                    gain *= local as f64 / c.fade_in as f64;
                }
                if left < c.fade_out {
                    gain *= left as f64 / c.fade_out as f64;
                }
                if let Some(duck) = &c.duck {
                    gain *= duck.gain(t);
                }
                let sample = if let Some(stretched) = &c.stretched {
                    stretched
                        .samples
                        .get(j.saturating_sub(stretched.first))
                        .copied()
                        .unwrap_or([0.; 2])
                        .map(f64::from)
                } else {
                    wave.at(c.source + self.clock.seconds(local))
                };
                for ch in 0..2 {
                    channels[j - first][ch] += sample[ch] * gain;
                }
            }
        }
        channels
            .into_iter()
            .flatten()
            .flat_map(|s| {
                (s.mul_add(32768., 0.).round().clamp(-32768., 32767.) as i16).to_le_bytes()
            })
            .collect()
    }
}
