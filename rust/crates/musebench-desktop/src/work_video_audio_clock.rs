//! Playback submits 20 ms blocks and MP4 submits picture-sized blocks.
//! Both sample the same half-open clip ranges on the same 48 kHz clock.
use super::RATE;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) struct Clock {
    start: u64,
    timebase: u64,
    pub(super) total: usize,
}

impl Clock {
    pub(super) fn new(start: u64, end: u64, timebase: u64) -> Result<Self, String> {
        if start >= end || end > i32::MAX as u64 || !(1..=1_000_000).contains(&timebase) {
            return Err("Invalid saved audio clock".into());
        }
        let total = ((end - start) * RATE as u64 + timebase / 2) / timebase;
        let total = usize::try_from(total).map_err(|_| "Audio range is too long")?;
        Ok(Self { start, timebase, total })
    }

    /// First output sample whose timestamp is at or after the boundary.
    pub(super) fn boundary(self, tick: u64) -> usize {
        (tick.saturating_sub(self.start) * RATE as u64).div_ceil(self.timebase)
            .min(self.total as u64) as usize
    }

    /// Absolute time in units of 1 / (timebase * sample rate). Even on a
    /// long timeline this stays exact, including fractional project ticks.
    pub(super) fn position(self, sample: usize) -> u64 {
        self.start * RATE as u64 + sample as u64 * self.timebase
    }

    pub(super) fn seconds(self, units: u64) -> f64 {
        units as f64 / (self.timebase * RATE as u64) as f64
    }
}

pub(super) fn units(ticks: u64) -> u64 { ticks * RATE as u64 }

/// The largest attack at any instant comes from the earliest still-active
/// start. The largest release comes from the most recent completed interval.
/// Keep both orderings, since a nested short clip can finish before its parent.
#[derive(Default)]
pub(super) struct Intervals {
    active: Vec<(u64, u64)>,
    endings: Vec<u64>,
}

impl Intervals {
    pub(super) fn new(mut spans: Vec<(u64, u64)>) -> Self {
        spans.sort_unstable();
        let mut result = Self::default();
        for (start, end) in spans {
            if result.active.last().is_none_or(|&(_, last)| end > last) {
                result.active.push((start, end));
            }
            result.endings.push(end);
        }
        result.endings.sort_unstable();
        result.endings.dedup();
        result
    }
}

pub(super) struct Duck {
    pub(super) amount: f64,
    pub(super) attack: u64,
    pub(super) release: u64,
    pub(super) spans: Arc<Intervals>,
}

impl Duck {
    pub(super) fn gain(&self, now: u64) -> f64 {
        let mut envelope = 0.0f64;
        let active = &self.spans.active;
        let i = active.partition_point(|&(_, end)| end <= now);
        if let Some(&(start, _)) = active.get(i) {
            if start <= now {
                if now - start >= self.attack { return self.amount; }
                envelope = (now - start) as f64 / self.attack as f64;
            }
        }
        if self.release > 0 {
            let endings = &self.spans.endings;
            let i = endings.partition_point(|&end| end <= now);
            if i > 0 {
                let tail = now - endings[i - 1];
                if tail < self.release {
                    envelope = envelope.max(1. - tail as f64 / self.release as f64);
                }
            }
        }
        1. - envelope * (1. - self.amount)
    }
}
