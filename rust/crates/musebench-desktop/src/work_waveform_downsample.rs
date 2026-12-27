//! Streaming, phase-aligned low-pass filter for the managed 8 kHz waveform.
//! Keep only the current packet and filter history at the native sample rate.
const OUTPUT_RATE: usize = 8000;
const PHASES: usize = 256;

pub(super) struct Filter {
    rate: usize,
    radius: usize,
    taps: Vec<std::sync::OnceLock<Vec<f32>>>,
    samples: Vec<f32>,
    start: usize,
}

impl Filter {
    pub(super) fn new(rate: u32) -> Self {
        let cutoff = 0.97 * OUTPUT_RATE as f64 / f64::from(rate);
        let radius = (16. / cutoff).ceil() as usize;
        // A 48 kHz source uses only phase zero. Build other kernels on demand.
        let taps = (0..=PHASES).map(|_| std::sync::OnceLock::new()).collect();
        Self {
            rate: rate as usize,
            radius,
            taps,
            samples: Vec::new(),
            start: 0,
        }
    }

    pub(super) fn push(&mut self, sample: f32) {
        self.samples.push(sample);
    }

    pub(super) fn drain(&mut self, output: &mut Vec<f32>, end: bool) {
        let len = self.start + self.samples.len();
        loop {
            // Compute each phase relative to the original clock. Packet boundaries and
            // fractional ratios such as 44100/8000 must never accumulate rounding error.
            let clock = output.len() * self.rate;
            let center = clock / OUTPUT_RATE;
            if center >= len || (!end && center + self.radius >= len) {
                let remove = center
                    .saturating_sub(self.radius)
                    .saturating_sub(self.start);
                self.samples.drain(..remove);
                self.start += remove;
                return;
            }
            let phase = ((clock % OUTPUT_RATE) * PHASES + OUTPUT_RATE / 2) / OUTPUT_RATE;
            let weights = self.taps[phase].get_or_init(|| {
                use std::f64::consts::PI;
                let cutoff = 0.97 * OUTPUT_RATE as f64 / self.rate as f64;
                let radius = self.radius;
                let fraction = phase as f64 / PHASES as f64;
                let mut weights: Vec<f32> = (0..2 * radius)
                    .map(|i| {
                        let x = i as f64 + 1. - radius as f64 - fraction;
                        let angle = PI * x * cutoff;
                        let sinc = if angle == 0. { 1. } else { angle.sin() / angle };
                        let window = PI * x / radius as f64;
                        (sinc * (0.42 + 0.5 * window.cos() + 0.08 * (2. * window).cos())) as f32
                    })
                    .collect();
                let sum: f32 = weights.iter().sum();
                for tap in &mut weights {
                    *tap /= sum;
                }
                weights
            });
            let first = center as isize + 1 - self.radius as isize;
            let value = if first >= 0 && center + self.radius < len {
                let i = first as usize - self.start;
                self.samples[i..]
                    .iter()
                    .zip(weights)
                    .map(|(a, b)| a * b)
                    .sum()
            } else {
                // Mirror the ends, including the one-sample case.
                weights
                    .iter()
                    .enumerate()
                    .map(|(i, w)| {
                        let pos = (first + i as isize).unsigned_abs();
                        let pos = if pos < len {
                            pos
                        } else {
                            (2 * len - 1).saturating_sub(pos)
                        };
                        self.samples[pos - self.start] * w
                    })
                    .sum()
            };
            output.push(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_ratio_builds_one_kernel() {
        let mut filter = Filter::new(48000);
        for _ in 0..4800 {
            filter.push(1.0);
        }
        let mut output = Vec::new();
        filter.drain(&mut output, true);
        assert_eq!(output.len(), 800);
        assert_eq!(filter.taps.iter().filter(|t| t.get().is_some()).count(), 1);
        assert!(output.iter().all(|x| (x - 1.0).abs() < 1e-5));
    }

    fn resample(input: &[f32], rate: u32, block: usize) -> Vec<f32> {
        let mut filter = Filter::new(rate);
        let mut out = Vec::new();
        for chunk in input.chunks(block) {
            for &x in chunk {
                filter.push(x);
            }
            filter.drain(&mut out, false);
        }
        filter.drain(&mut out, true);
        out
    }

    #[test]
    fn native_rate_packets_do_not_shift_fractional_output_phases() {
        let signal: Vec<_> = (0..4411).map(|n| (n as f32 * 0.05).sin()).collect();
        let whole = resample(&signal, 44100, signal.len());
        assert_eq!(whole.len(), 801);
        assert_eq!(resample(&signal, 44100, 127), whole);
        assert!((resample(&[0.75], 192000, 1)[0] - 0.75).abs() < 0.00001);
    }

    #[test]
    fn managed_mono_suppresses_out_of_band_tones() {
        let tone: Vec<_> = (0..4800)
            .map(|n| (n as f64 * std::f64::consts::FRAC_PI_4).sin() as f32)
            .collect();
        let out = resample(&tone, 48000, 1024);
        assert!(out[20..780].iter().all(|x| x.abs() < 0.001));
    }
}
