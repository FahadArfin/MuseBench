//! Bounded source waveforms. No timeline gain, mute, speed, trim or playback is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recipe {
    SourceFirstChannel,
    ManagedMono,
}
pub const MAX_SOURCE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_SECONDS: usize = 600;
pub const MAX_DECODED_BYTES: usize = 128 * 1024 * 1024;
#[derive(Clone, Debug)]
pub struct Decoded {
    pub recipe: Recipe,
    pub peaks: Vec<f32>,
    pub duration_seconds: f64,
    pub source_duration_seconds: f64,
    pub channels: u32,
    pub sample_rate: u32,
    pub truncated: bool,
}
impl Decoded {
    pub fn valid(&self, recipe: Recipe) -> bool {
        self.recipe == recipe
            && self.duration_seconds.is_finite()
            && self.duration_seconds > 0.0
            && self.duration_seconds <= MAX_SECONDS as f64
            && self.source_duration_seconds.is_finite()
            && self.source_duration_seconds > 0.0
            && (1..=2).contains(&self.channels)
            && (8000..=192000).contains(&self.sample_rate)
            && match recipe {
                Recipe::SourceFirstChannel => self.peaks.len() == 200,
                Recipe::ManagedMono => {
                    self.sample_rate == 8000 && !self.peaks.is_empty() && self.peaks.len() <= 1000
                }
            }
            && self
                .peaks
                .iter()
                .all(|p| p.is_finite() && *p >= 0.0 && (recipe != Recipe::ManagedMono || *p <= 1.0))
    }
    /// Input is exactly the first channel, or the mono decoder output, at the reported rate.
    pub fn pool(
        samples: &[f32],
        rate: u32,
        channels: u32,
        recipe: Recipe,
        source_duration_seconds: f64,
        truncated: bool,
        current: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        if samples.is_empty()
            || samples.len() > MAX_DECODED_BYTES / 4
            || !(8000..=192000).contains(&rate)
            || samples.len() > MAX_SECONDS * rate as usize
            || !current()
        {
            return Err("Waveform decode limit or cancellation".into());
        }
        let mut peaks = Vec::new();
        let (count, step) = match recipe {
            Recipe::SourceFirstChannel => (200, 0),
            Recipe::ManagedMono => {
                let step = samples.len().div_ceil(1000);
                (samples.len().div_ceil(step), step)
            }
        };
        for i in 0..count {
            if !current() {
                return Err("Waveform read cancelled".into());
            }
            let (a, b) = if step == 0 {
                (samples.len() * i / count, samples.len() * (i + 1) / count)
            } else {
                (i * step, ((i + 1) * step).min(samples.len()))
            };
            let mut peak = 0f32;
            for (j, x) in samples[a..b].iter().enumerate() {
                if j % 4096 == 0 && !current() {
                    return Err("Waveform read cancelled".into());
                }
                if !x.is_finite() {
                    return Err("Non-finite decoded audio sample".into());
                }
                peak = peak.max(x.abs());
            }
            peaks.push(if recipe == Recipe::ManagedMono {
                peak.min(1.0)
            } else {
                peak
            });
        }
        let value = Self {
            recipe,
            peaks,
            duration_seconds: samples.len() as f64 / f64::from(rate),
            source_duration_seconds,
            channels,
            sample_rate: rate,
            truncated,
        };
        if !value.valid(recipe) {
            return Err("Invalid decoded waveform".into());
        }
        Ok(value)
    }
}
#[derive(Clone, Debug)]
pub struct Waveform {
    pub item: String,
    pub revision: u64,
    pub clip_id: String,
    pub asset_id: String,
    pub hash: String,
    pub decoded: Decoded,
}
impl Waveform {
    pub fn matches(&self, item: &str, revision: u64, clip: &str) -> bool {
        self.item == item && self.revision == revision && self.clip_id == clip
    }
}
