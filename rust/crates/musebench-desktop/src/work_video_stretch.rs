//! Bounded stereo WSOLA: vary grain advance, not sample rate, so playback speed preserves pitch.
//! A common offset is chosen for both channels. Only the admitted source interval can be sampled.
use std::time::Instant;
const HOP: usize = 480; // 10 ms at the fixed 48 kHz output rate.
const WINDOW: usize = HOP * 2;
const SEARCH: usize = 240;
pub(super) fn render(
    frames: usize,
    speed: f64,
    source_frames: usize,
    budget: &mut usize,
    end: Instant,
    active: &impl Fn() -> bool,
    read: impl Fn(usize) -> [f64; 2],
) -> Result<Vec<[f32; 2]>, String> {
    let check = || {
        if active() && Instant::now() < end {
            Ok(())
        } else {
            Err("Audio preparation stopped".to_string())
        }
    };
    check()?;
    if !(0.25..=4.).contains(&speed) || !speed.is_finite() {
        return Err("Unsupported saved playback speed".into());
    }
    let bytes=frames.checked_mul(std::mem::size_of::<[f32;2]>()).filter(|n|*n<=*budget).ok_or("Speed-adjusted sound exceeds the bounded audio budget; shorten the range or seek closer to its end")?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(frames)
        .map_err(|_| "Audio allocation unavailable")?;
    output.resize(frames, [0.; 2]);
    *budget -= bytes;
    let sample = |i| {
        if i < source_frames {
            read(i).map(|v| if v.is_finite() { v.clamp(f32::MIN as f64, f32::MAX as f64) as f32 } else { 0. })
        } else {
            [0.; 2]
        }
    };
    for (i, value) in output.iter_mut().take(WINDOW).enumerate() {
        *value = sample(i);
    }
    let mut scratch = vec![[0f32; 2]; WINDOW + SEARCH * 2];
    for at in (HOP..frames).step_by(HOP) {
        check()?;
        let nominal = (at as f64 * speed).round() as usize;
        let low = nominal.saturating_sub(SEARCH);
        let high = nominal
            .saturating_add(SEARCH)
            .min(source_frames.saturating_sub(1))
            .max(low);
        let overlap = HOP.min(frames - at);
        let needed = high - low + WINDOW;
        if needed > scratch.len() {
            return Err("Invalid audio search window".into());
        }
        for (i, value) in scratch.iter_mut().take(needed).enumerate() {
            *value = sample(low + i);
        }
        let score = |offset: usize, stride: usize| {
            let (mut dot, mut left, mut right) = (0f64, 0f64, 0f64);
            for i in (0..overlap).step_by(stride) {
                for ch in 0..2 {
                    let a = f64::from(output[at + i][ch]);
                    let b = f64::from(scratch[offset + i][ch]);
                    dot += a * b;
                    left += a * a;
                    right += b * b;
                }
            }
            if left < 1e-12 || right < 1e-12 {
                if left < 1e-12 && right < 1e-12 {
                    0.
                } else {
                    -1.
                }
            } else {
                dot / (left * right).sqrt()
            }
        };
        let target = nominal.clamp(low, high) - low;
        let mut best = target;
        let mut quality = score(best, 8);
        for offset in (0..=high - low).step_by(4) {
            if offset % 64 == 0 {
                check()?;
            }
            let value = score(offset, 8);
            if value > quality + 1e-9
                || (value - quality).abs() <= 1e-9
                    && offset.abs_diff(target) < best.abs_diff(target)
            {
                best = offset;
                quality = value;
            }
        }
        let center = best;
        quality = score(best, 1);
        for offset in center.saturating_sub(3)..=(center + 3).min(high - low) {
            let value = score(offset, 1);
            if value > quality + 1e-9
                || (value - quality).abs() <= 1e-9
                    && offset.abs_diff(target) < best.abs_diff(target)
            {
                best = offset;
                quality = value;
            }
        }
        for i in 0..WINDOW.min(frames - at) {
            let next = scratch[best + i];
            if i < HOP {
                let weight = i as f32 / HOP as f32;
                for ch in 0..2 {
                    output[at + i][ch] = (f64::from(output[at + i][ch]) * (1. - f64::from(weight))
                        + f64::from(next[ch]) * f64::from(weight)) as f32;
                }
            } else {
                output[at + i] = next;
            }
        }
    }
    check()?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extreme_finite_samples_do_not_become_infinite() {
        let end = Instant::now() + std::time::Duration::from_secs(1);
        let mut budget = 8 * 1200;
        let output = render(1200, 1., 1200, &mut budget, end, &|| true, |_| [f64::MAX, f64::MIN]).unwrap();
        assert!(output.iter().flatten().all(|sample| sample.is_finite()));
    }
    #[test]
    fn allocation_deadline_and_cancel_are_bounded() {
        let end = Instant::now() + std::time::Duration::from_secs(1);
        let mut budget = 8;
        assert!(
            render(10000, 0.5, 5000, &mut budget, end, &|| true, |_| panic!(
                "Over-budget input was read"
            ))
            .is_err()
        );
        assert_eq!(budget, 8);
        assert!(
            render(1, 2., 1, &mut budget, Instant::now(), &|| true, |_| panic!(
                "Expired input was read"
            ))
            .is_err()
        );
        assert!(render(1, 2., 1, &mut budget, end, &|| false, |_| panic!(
            "Cancelled input was read"
        ))
        .is_err());
    }
}
