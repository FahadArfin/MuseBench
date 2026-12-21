//! One explicitly prepared, session-local picture cache. A clip proxy holds
//! source pictures. A timeline cache holds already composited preview PNGs.
//! Neither can supply sound or enter the export path.
use super::{Arc, AtomicBool, Duration, Frames, Instant, Ordering, Plan, Prepared, Saved};
use crate::work_document_export::{footage::{self, Footage}, h264::Mta};
use image::{DynamicImage, ImageFormat, RgbaImage, codecs::jpeg::JpegEncoder};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const LIMIT: usize = 12 * 1024 * 1024;
const MAX_FRAMES: usize = 600;
const MAX_SECONDS: u64 = 30;
const TIMELINE_LIMIT: usize = 48 * 1024 * 1024;
const TIMELINE_FRAMES: usize = 300;
const TIMELINE_SECONDS: u64 = 10;

struct Key {
    item: String,
    revision: u64,
    document: [u8; 32],
    source: Source,
}

enum Source {
    Clip { clip: String, asset: String, hash: String, media_type: String },
    Timeline,
}

// The held document includes every source hash, track order, transform and
// caption. Stream its identity once per playback binding, never per frame.
fn signature(doc: &Value) -> Option<[u8; 32]> {
    struct Writer(Sha256);
    impl std::io::Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let mut writer = Writer(Sha256::new());
    serde_json::to_writer(&mut writer, doc).ok()?;
    Some(writer.0.finalize().into())
}

struct Samples {
    ticks: Vec<u64>,
    until: u64,
}

impl Samples {
    fn new(data: &Value, first: u64, end: u64, seconds: u64, limit: usize) -> Result<Self, String> {
        let tb = data["timebase"].as_u64().ok_or("Invalid timeline clock")?;
        let fps = data["frameRate"]["numerator"].as_u64().ok_or("Invalid frame rate")?;
        let den = data["frameRate"]["denominator"].as_u64().ok_or("Invalid frame rate")?;
        Self::grid(first, end, tb, (fps, den), seconds, limit)
    }

    fn grid(
        first: u64, end: u64, tb: u64, (fps, den): (u64, u64), seconds: u64, limit: usize,
    ) -> Result<Self, String> {
        if !(1..=1_000_000).contains(&tb) || !(1..=120_000).contains(&fps) || !(1..=1001).contains(&den) {
            return Err("Invalid video preview clock".into());
        }
        if first >= end || end > i32::MAX as u64 || fps < den || fps > 120 * den || fps > tb * den {
            return Err("Choose a valid preview interval inside the project.".into());
        }
        let mut until = end.min(first + seconds * tb);
        let mut ticks = vec![first];
        // An exact in-point may sit between project frames. Include it, then
        // sample the absolute rational frame grid, with no accumulated drift.
        let unit = tb * den;
        let mut number = first * fps / unit;
        while ticks.len() <= limit {
            number += 1;
            let tick = (number * unit + fps / 2) / fps;
            if tick >= until { break; }
            if tick <= first { continue; }
            if ticks.len() == limit {
                until = tick;
                break;
            }
            ticks.push(tick);
        }
        // A range ends on its last visible tick, even between project frames.
        if ticks.len() < limit && ticks.last().copied() != Some(until - 1) {
            ticks.push(until - 1);
        }
        Ok(Self { ticks, until })
    }
}

pub(crate) fn timeline_cache_end(
    first: u32, end: u32, tb: u64, rate: (u32, u32),
) -> Result<u64, String> {
    // Restrict the held asset list as well as the eventual cache. At high
    // frame rates the frame cap can arrive before the ten-second boundary.
    let samples = Samples::grid(
        u64::from(first), u64::from(end), tb, (u64::from(rate.0), u64::from(rate.1)),
        TIMELINE_SECONDS, TIMELINE_FRAMES,
    )?;
    Ok(samples.until)
}

pub(crate) struct ProxySource {
    key: Key,
    bytes: Vec<u8>,
    original: Option<Arc<footage::movies::Original>>,
    first: u64,
    samples: Samples,
    start: u64,
    source_in: f64,
    speed: f64,
    timebase: f64,
}

pub(crate) struct Proxy {
    key: Key,
    enabled: AtomicBool,
    first: u64,
    until: u64,
    frames: BTreeMap<u64, Arc<[u8]>>,
    bytes: usize,
}

impl ProxySource {
    pub(crate) fn capture(saved: &Saved, clip_id: &str, from: u32, to: u32) -> Result<Self, String> {
        Self::capture_movies(saved, &Default::default(), clip_id, from, to, &|| true)
    }
    pub(crate) fn capture_movies(
        saved: &Saved, files: &footage::movies::Files, clip_id: &str,
        from: u32, to: u32, current: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        let doc = &saved.document;
        let data = &doc["data"];
        let c = data["tracks"].as_array().ok_or("Missing video timeline")?.iter()
            .flat_map(|track| track["clips"].as_array().into_iter().flatten())
            .find(|c| c["id"] == clip_id && c["kind"] == "video")
            .ok_or("Select a managed video clip")?;
        let asset = c["assetId"].as_str().ok_or("Missing movie reference")?;
        let hash = doc["assets"].as_array().and_then(|a| a.iter().find(|a| a["id"] == asset))
            .and_then(|a| a["hash"].as_str()).ok_or("Missing saved movie identity")?;
        let original = footage::movies::capture(saved, files, current)?.remove(asset);
        let media = original.as_ref().map(|movie| &movie.header)
            .or_else(|| saved.assets.get(asset)).ok_or("Missing original movie")?;
        // Check the container before the private copy and again at decoder
        // creation, independently of whether a preview was previously open.
        let _ = footage::inspect(&media.bytes, &media.media_type)?;
        let first = u64::from(from);
        let until = u64::from(to);
        let start = c["start"].as_u64().ok_or("Invalid clip start")?;
        let duration = c["duration"].as_u64().ok_or("Invalid clip length")?;
        if first < start || until <= first || until > start.saturating_add(duration) {
            return Err("Choose a nonempty interval within the selected clip.".into());
        }
        let speed = c["speed"].as_f64().ok_or("Missing saved speed")?;
        let source_in = c["sourceIn"].as_f64().ok_or("Missing source in")?;
        let timebase = data["timebase"].as_f64().ok_or("Invalid timeline clock")?;
        let samples = Samples::new(data, first, until, MAX_SECONDS, MAX_FRAMES)?;
        Ok(Self {
            key: Key {
                item: doc["id"].as_str().ok_or("Missing project identity")?.to_owned(),
                revision: doc["revision"].as_u64().ok_or("Missing video revision")?,
                document: signature(doc).ok_or("Invalid video snapshot")?,
                source: Source::Clip {
                    clip: clip_id.into(), asset: asset.into(), hash: hash.into(),
                    media_type: media.media_type.clone(),
                },
            },
            bytes: if original.is_some() { Vec::new() } else { media.bytes.clone() },
            original,
            first, samples, start, source_in, speed, timebase,
        })
    }

    pub(crate) fn prepare(self, live: Arc<AtomicBool>) -> Result<Proxy, String> {
        std::thread::Builder::new().name("Work clip proxy".into())
            .spawn(move || self.decode(&live))
            .map_err(|_| "Could not start the video proxy worker")?
            .join().map_err(|_| "The video proxy worker stopped early")?
    }

    fn decode(self, live: &AtomicBool) -> Result<Proxy, String> {
        let deadline = Instant::now() + Duration::from_secs(45);
        let active = || live.load(Ordering::Acquire) && Instant::now() < deadline;
        if !active() { return Err("Proxy cancelled".into()); }
        let _apartment = Mta::open()?;
        let Source::Clip { media_type, .. } = &self.key.source else {
            return Err("Missing selected clip".into());
        };
        let mut source = match &self.original {
            Some(movie) => Footage::open_file(movie, &active)?,
            None => Footage::open_managed(&self.bytes, media_type, &active)?,
        };
        let mut frames = BTreeMap::new();
        let mut bytes = 0usize;
        let mut until = self.samples.until;
        for tick in self.samples.ticks {
            if !active() { return Err("Proxy cancelled or timed out. Try a shorter range.".into()); }
            let seconds = (self.source_in + (tick - self.start) as f64 * self.speed) / self.timebase;
            let source_frame = source.at(seconds, deadline, &active)?;
            let (w, h) = source_frame.dimensions();
            let scale = (480. / f64::from(w.max(h))).min(1.);
            let width = (f64::from(w) * scale).round().max(1.) as u32;
            let height = (f64::from(h) * scale).round().max(1.) as u32;
            let small = image::imageops::thumbnail(source_frame, width, height);
            let rgb = DynamicImage::ImageRgba8(small).into_rgb8();
            let mut encoded = Vec::new();
            JpegEncoder::new_with_quality(&mut encoded, 78).encode_image(&rgb)
                .map_err(|_| "Could not encode a playback proxy frame")?;
            if encoded.len() > LIMIT - bytes { until = tick; break; }
            bytes += encoded.len();
            frames.insert(tick, Arc::from(encoded));
        }
        if !active() || frames.is_empty() { return Err("No proxy frames were prepared.".into()); }
        Ok(Proxy {
            key: self.key, enabled: AtomicBool::new(true), first: self.first,
            until, frames, bytes,
        })
    }
}

impl Prepared {
    /// Called only on the background executor, after releasing the library
    /// lock. All readers and the compositor stay on this worker's own MTA.
    pub(crate) fn timeline_cache(self, live: Arc<AtomicBool>) -> Result<Proxy, String> {
        std::thread::Builder::new().name("Work timeline cache".into())
            .spawn(move || self.render_cache(&live))
            .map_err(|_| "Could not start timeline preparation")?
            .join().map_err(|_| "Timeline preparation stopped early")?
    }

    fn render_cache(self, live: &AtomicBool) -> Result<Proxy, String> {
        let deadline = Instant::now() + super::DEADLINE;
        let current = || live.load(Ordering::Acquire) && Instant::now() < deadline;
        if !current() { return Err("Timeline preparation cancelled".into()); }
        let doc = &self.saved.document;
        let samples = Samples::new(&doc["data"], self.start, self.end, TIMELINE_SECONDS, TIMELINE_FRAMES)?;
        let key = Key {
            item: self.item, revision: self.revision, source: Source::Timeline,
            document: signature(doc).ok_or("Invalid saved video snapshot")?,
        };
        let _apartment = Mta::open()?;
        let plan = Plan::playback(doc, self.start, samples.until)?;
        let images = super::decoded_images(&self.saved, &plan, &current)?;
        if !current() { return Err("Timeline preparation cancelled or timed out".into()); }
        // No selected-clip proxy is attached. Compose every visible source,
        // title, transition and caption at the same ticks as live playback.
        let mut compositor = Frames::new(&plan)?;
        compositor.movies = self.movies.clone();
        let mut frames: BTreeMap<u64, Arc<[u8]>> = BTreeMap::new();
        let mut bytes = 0usize;
        let mut until = samples.until;
        for tick in samples.ticks {
            if !current() { return Err("Timeline preparation cancelled or timed out".into()); }
            let frame = compositor.render(&self.saved, &plan, &images, tick as f64, deadline, &current)?;
            let png = super::preview_png(&frame, deadline, &current)?;
            // Retain a single allocation for consecutive still frames.
            let prior = frames.last_key_value().map(|(_, p)| p).filter(|p| &p[..] == png.as_slice());
            let picture = if let Some(prior) = prior {
                prior.clone()
            } else {
                if png.len() > TIMELINE_LIMIT - bytes { until = tick; break; }
                bytes += png.len();
                Arc::from(png)
            };
            frames.insert(tick, picture);
        }
        if !current() || frames.is_empty() {
            return Err("No timeline frames were prepared. Try a shorter range.".into());
        }
        Ok(Proxy { key, enabled: AtomicBool::new(true), first: self.start, until, frames, bytes })
    }
}

impl Proxy {
    pub(crate) fn set_enabled(&self, enabled: bool) { self.enabled.store(enabled, Ordering::Release); }
    pub(crate) fn enabled(&self) -> bool { self.enabled.load(Ordering::Acquire) }
    pub(crate) fn span(&self) -> (u64, u64) { (self.first, self.until) }
    pub(crate) fn bytes(&self) -> usize { self.bytes }
    pub(crate) fn frame_count(&self) -> usize { self.frames.len() }
    pub(crate) fn matches(&self, item: &str, revision: u64) -> bool {
        self.key.item == item && self.key.revision == revision
    }

    pub(crate) fn matches_saved(&self, saved: &Saved) -> bool {
        let doc = &saved.document;
        doc["id"] == self.key.item && doc["revision"].as_u64() == Some(self.key.revision)
            && signature(doc) == Some(self.key.document)
    }

    pub(crate) fn composed(&self, tick: u64) -> Option<Vec<u8>> {
        if !matches!(&self.key.source, Source::Timeline) || !self.enabled() { return None; }
        Some(self.frames.get(&tick)?.to_vec())
    }

    pub(crate) fn frame(&self, saved: &Saved, c: &Value, tick: f64) -> Option<RgbaImage> {
        self.frame_for_movies(saved, &Default::default(), c, tick)
    }
    pub(crate) fn frame_for_movies(
        &self, saved: &Saved, movies: &footage::movies::Movies, c: &Value, tick: f64,
    ) -> Option<RgbaImage> {
        let Source::Clip { clip, asset, hash, media_type } = &self.key.source else { return None; };
        let doc = &saved.document;
        if !self.enabled() || tick.fract() != 0. || tick < self.first as f64 || tick >= self.until as f64
            || !self.matches(doc["id"].as_str()?, doc["revision"].as_u64()?)
            || c["id"] != *clip || c["assetId"] != *asset
            || movies.get(asset).map(|m| &m.header)
                .or_else(|| saved.assets.get(asset))?.media_type != *media_type
            || !doc["assets"].as_array()?.iter().any(|a| a["id"] == *asset && a["hash"] == *hash)
        { return None; }
        let encoded = self.frames.get(&(tick as u64))?;
        image::load_from_memory_with_format(encoded, ImageFormat::Jpeg).ok().map(|p| p.into_rgba8())
    }
}
