//! Retain only samples touched by the selected timeline range. A file-backed
//! movie may start with preroll before the first selected sample. Offsets
//! are collected in source order, then addressed in presentation order.
use super::super::container::AudioSpan;
use std::ops::Range;

#[derive(Default)]
pub(crate) struct Windows {
    seconds: Vec<(f64, f64)>,
}

impl Windows {
    pub(crate) fn add(&mut self, from: f64, to: f64) -> Result<(), String> {
        if !from.is_finite() || !to.is_finite() || from < 0. || to < from {
            return Err("Invalid audio source range".into());
        }
        self.seconds.push((from, to));
        Ok(())
    }

    pub(super) fn capture(
        &self,
        rate: usize,
        channels: usize,
        delay: f64,
        skip: usize,
        frames: Option<usize>,
        budget: usize,
    ) -> Result<Capture, String> {
        if !delay.is_finite() || !(1..=2).contains(&channels) || rate == 0 {
            return Err("Invalid decoded audio clock".into());
        }
        let max_frames = frames.unwrap_or_else(|| rate.saturating_mul(7201));
        let ranges = self.requested(rate, delay, max_frames);
        Capture::prepare(ranges, channels, skip, max_frames, budget)
    }

    /// Collect a union of the requested source frames so repeated and
    /// out-of-order edits need only one forward pass through the decoder.
    /// Explicit gaps have no PCM allocation and no presentation offset.
    pub(super) fn capture_edits(
        &self,
        rate: usize,
        channels: usize,
        delay: f64,
        segments: &[AudioSpan],
        budget: usize,
    ) -> Result<Capture, String> {
        if rate == 0 || !(1..=2).contains(&channels) || !delay.is_finite()
            || !(1..=64).contains(&segments.len())
        {
            return Err("Invalid edited audio clock".into());
        }
        let limit = rate.checked_mul(7201).ok_or("Audio clock overflow")?;
        let mut frames = 0;
        for segment in segments {
            if segment.start != frames || segment.len == 0 {
                return Err("Invalid audio edit boundaries".into());
            }
            frames = segment.start.checked_add(segment.len).filter(|&n| n <= limit)
                .ok_or("Audio edit exceeds timeline limit")?;
            if let Some(source) = segment.source {
                source.checked_add(segment.len).filter(|&n| n <= limit)
                    .ok_or("Audio edit exceeds source limit")?;
            }
        }

        let mut spans = Vec::new();
        let mut sources = Vec::new();
        let mut index = 0;
        for range in merge(self.requested(rate, delay, frames)) {
            while index < segments.len() {
                let segment = &segments[index];
                if segment.start >= range.end { break; }
                let end = segment.start + segment.len;
                let lo = range.start.max(segment.start);
                let hi = range.end.min(end);
                if let Some(source) = segment.source.filter(|_| lo < hi) {
                    let from = source + (lo - segment.start);
                    sources.push(from..from + (hi - lo));
                    spans.push((lo..hi, from));
                }
                if end > range.end { break; }
                index += 1;
            }
        }

        let mut capture = Capture::prepare(sources, channels, 0, limit, budget)?;
        for (_, source) in &mut spans {
            *source = capture.layout.stored_offset(*source).ok_or("Invalid audio edit map")?;
        }
        capture.presentation = Some(Layout { spans, frames });
        Ok(capture)
    }

    fn requested(&self, rate: usize, delay: f64, max_frames: usize) -> Vec<Range<usize>> {
        let mut ranges = Vec::with_capacity(self.seconds.len());
        for &(from, to) in &self.seconds {
            // Keep a neighbor on either side for linear interpolation and
            // rounding between the track, source and 48 kHz output clocks.
            let first = (((from - delay) * rate as f64).floor() as usize).saturating_sub(2);
            let end = (((to - delay) * rate as f64).ceil() as usize)
                .saturating_add(2).min(max_frames);
            if first < end {
                ranges.push(first..end);
            }
        }
        ranges
    }
}

fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_unstable_by_key(|r| r.start);
    let mut spans = Vec::<Range<usize>>::new();
    for range in ranges {
        if let Some(previous) = spans.last_mut() {
            if range.start <= previous.end {
                previous.end = previous.end.max(range.end);
                continue;
            }
        }
        spans.push(range);
    }
    spans
}

impl Capture {
    fn prepare(
        ranges: Vec<Range<usize>>,
        channels: usize,
        skip: usize,
        max_frames: usize,
        budget: usize,
    ) -> Result<Self, String> {
        let mut count = 0;
        let spans = merge(ranges).into_iter().map(|range| {
            let offset = count;
            count += range.len();
            (range, offset)
        }).collect();
        let stride = channels * 2;
        let bytes = count.checked_mul(stride).filter(|&n| n <= budget)
            .ok_or("Selected audio exceeds the decoded audio budget")?;
        let mut samples = Vec::new();
        samples.try_reserve_exact(bytes).map_err(|_| "Audio allocation failed")?;
        Ok(Capture {
            layout: Layout { spans, frames: 0 },
            presentation: None,
            samples, stride, skip, next: 0, raw_frames: 0, max_frames,
        })
    }
}

pub(crate) struct Layout {
    spans: Vec<(Range<usize>, usize)>,
    pub(crate) frames: usize,
}
impl Layout {
    pub(crate) fn offset(&self, frame: usize) -> Option<usize> {
        if frame >= self.frames { return None; }
        self.stored_offset(frame)
    }
    fn stored_offset(&self, frame: usize) -> Option<usize> {
        let i = self.spans.partition_point(|(span, _)| span.end <= frame);
        let (span, start) = self.spans.get(i)?;
        span.contains(&frame).then(|| start + (frame - span.start))
    }
}

pub(super) struct Capture {
    layout: Layout,
    presentation: Option<Layout>,
    samples: Vec<u8>,
    stride: usize,
    skip: usize,
    next: usize,
    pub(super) raw_frames: usize,
    max_frames: usize,
}

impl Capture {
    pub(super) fn next_requested(&self) -> Option<usize> {
        self.layout.spans.get(self.next)?.0.start.checked_add(self.skip)
    }
    pub(super) fn resume_before_window(&mut self, frame: usize) -> Result<(), String> {
        if frame < self.raw_frames || self.next_requested().is_none_or(|start| frame > start) {
            return Err("Seek missed the requested audio range".into());
        }
        self.raw_frames = frame;
        Ok(())
    }
    pub(super) fn complete(&self) -> bool {
        self.next >= self.layout.spans.len()
    }
    pub(super) fn append(
        &mut self,
        frames: usize,
        mut write: impl FnMut(Range<usize>, &mut Vec<u8>),
    ) -> Result<(), String> {
        let packet_start = self.raw_frames;
        self.raw_frames = packet_start.checked_add(frames).ok_or("Audio clock overflow")?;
        let end = self.raw_frames.saturating_sub(self.skip).min(self.max_frames);
        let start = packet_start.saturating_sub(self.skip);
        self.layout.frames = end;
        while let Some((range, _)) = self.layout.spans.get(self.next) {
            if range.start >= end { break; }
            let lo = range.start.max(start);
            let hi = range.end.min(end);
            if hi > lo {
                let expected = self.samples.len() + (hi - lo) * self.stride;
                write(lo + self.skip - packet_start..hi + self.skip - packet_start, &mut self.samples);
                if self.samples.len() != expected { return Err("Misaligned PCM block".into()); }
            }
            if range.end > end { break; }
            self.next += 1;
        }
        Ok(())
    }
    pub(super) fn finish_checked(
        mut self, rate: usize, channels: usize, delay: f64,
    ) -> Result<super::Decoded, String> {
        if let Some(layout) = self.presentation.take() {
            if !self.complete() {
                return Err("Missing samples in selected audio edits".into());
            }
            self.layout = layout;
        }
        Ok(self.finish(rate, channels, delay))
    }

    pub(super) fn finish(self, rate: usize, channels: usize, delay: f64) -> super::Decoded {
        debug_assert!(self.presentation.is_none());
        super::Decoded {
            samples: self.samples, layout: self.layout, rate, channels, delay,
        }
    }
}

#[cfg(test)]
mod edited_pcm_tests {
    use super::*;

    fn span(start: usize, source: Option<usize>, len: usize) -> AudioSpan {
        AudioSpan { start, source, len }
    }

    #[::core::prelude::v1::test]
    fn edited_pcm_reorders_and_shares_source_samples_around_silence() {
        let mut windows = Windows::default();
        windows.add(0., 1.).unwrap();
        let edits = [
            span(0, Some(12), 4), span(4, None, 3),
            span(7, Some(2), 2), span(9, Some(13), 3),
        ];
        assert!(windows.capture_edits(48_000, 1, 0., &edits, 11).is_err());
        let mut capture = windows.capture_edits(48_000, 1, 0., &edits, 12).unwrap();
        assert_eq!(capture.next_requested(), Some(2));
        capture.append(6, |range, samples| {
            for n in range { samples.extend((n as i16).to_le_bytes()); }
        }).unwrap();
        assert_eq!(capture.next_requested(), Some(12));
        assert!(capture.resume_before_window(13).is_err());
        capture.resume_before_window(10).unwrap();
        capture.append(6, |range, samples| {
            for n in range { samples.extend(((n + 10) as i16).to_le_bytes()); }
        }).unwrap();
        let decoded = capture.finish_checked(48_000, 1, 0.).unwrap();
        assert_eq!(decoded.samples.len(), 12);
        assert_eq!(decoded.layout.frames, 12);
        let value = |i| decoded.layout.offset(i).map(|n| decoded.samples[n * 2]);
        assert_eq!(value(0), Some(12));
        assert_eq!(value(3), Some(15));
        assert_eq!(value(4), None);
        assert_eq!(value(6), None);
        assert_eq!(value(7), Some(2));
        assert_eq!(value(8), Some(3));
        assert_eq!(value(9), Some(13));
        assert_eq!(value(11), Some(15));
        assert_eq!(value(12), None);
    }

    #[::core::prelude::v1::test]
    fn edited_pcm_charges_only_selected_frames_and_rejects_truncation() {
        let mut windows = Windows::default();
        windows.add(1.5, 1.75).unwrap();
        let edits = [span(0, None, 50), span(50, Some(500), 100)];
        let mut capture = windows.capture_edits(100, 2, 0.5, &edits, 116).unwrap();
        assert_eq!(capture.next_requested(), Some(548));
        capture.resume_before_window(548).unwrap();
        capture.append(28, |range, bytes| bytes.resize(range.len() * 4, 0)).unwrap();
        assert!(capture.finish_checked(100, 2, 0.5).is_err());
        let gap = windows.capture_edits(100, 2, 1.5, &edits, 0).unwrap();
        assert!(gap.complete());
        let sound = gap.finish_checked(100, 2, 1.5).unwrap();
        assert_eq!(sound.layout.frames, 150);
        assert_eq!(sound.layout.offset(5), None);
        assert!(sound.samples.is_empty());
    }

    #[::core::prelude::v1::test]
    fn edited_pcm_rejects_overflow_and_implicit_gaps() {
        let windows = Windows::default();
        for edits in [
            vec![span(0, Some(usize::MAX), 2)],
            vec![span(0, None, 3), span(4, Some(2), 4)],
            vec![span(0, Some(1), 4), span(3, None, 2)],
        ] {
            assert!(windows.capture_edits(100, 1, 0., &edits, 0).is_err());
        }
    }
}
