//! A single provider observation. Never join receipts or infer a retry time.
pub(super) const REFRESH_MS: u64 = 300_000;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Estimate {
    NoExhaustion,
    Unverified,
    Incomplete,
    Latest { count: usize, reset_ms: i64 },
}

pub(super) fn estimate(
    windows: impl Iterator<Item = (f64, Option<i64>)>,
    observed_ms: Option<i64>,
    now_ms: i64,
) -> Estimate {
    let mut count = 0;
    let mut latest = 0;
    for (remaining, reset) in windows {
        // The platform clamps overuse to zero. Never use the rounded UI percentage.
        if remaining != 0.0 {
            continue;
        }
        let Some(age) = observed_ms.and_then(|at| now_ms.checked_sub(at)) else {
            return Estimate::Unverified;
        };
        if !(0..REFRESH_MS as i64).contains(&age) {
            return Estimate::Unverified;
        }
        let Some(at) = reset.filter(|&at| at > now_ms) else {
            // Even one elapsed reset invalidates this combined snapshot.
            return Estimate::Incomplete;
        };
        latest = latest.max(at);
        count += 1;
    }
    if count == 0 {
        Estimate::NoExhaustion
    } else {
        Estimate::Latest {
            count,
            reset_ms: latest,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Estimate::*, *};
    const NOW: i64 = 1_800_000_000_000;

    #[::core::prelude::v1::test]
    fn allowance_reset_uses_only_exhausted_windows_in_either_order() {
        let early = (0., Some(NOW + 100));
        let late = (0., Some(NOW + 200));
        for pair in [[early, late], [late, early]] {
            assert_eq!(
                estimate(pair.into_iter(), Some(NOW), NOW),
                Latest {
                    count: 2,
                    reset_ms: NOW + 200
                }
            );
        }
        for pair in [[early, (0.1, None)], [(1., late.1), early]] {
            assert_eq!(
                estimate(pair.into_iter(), Some(NOW - 1), NOW),
                Latest {
                    count: 1,
                    reset_ms: NOW + 100
                }
            );
        }
        assert_eq!(estimate([(0.1, None)].into_iter(), None, NOW), NoExhaustion);
        assert_eq!(estimate(std::iter::empty(), None, NOW), NoExhaustion);
    }

    #[::core::prelude::v1::test]
    fn allowance_reset_requires_every_exhausted_reset_to_be_future() {
        for at in [None, Some(NOW), Some(NOW - 1)] {
            let windows = [(0., Some(NOW + 1)), (0., at)];
            assert_eq!(estimate(windows.into_iter(), Some(NOW), NOW), Incomplete);
        }
    }

    #[::core::prelude::v1::test]
    fn allowance_reset_rejects_unknown_stale_future_and_overflowing_ages() {
        for at in [
            None,
            Some(NOW - REFRESH_MS as i64),
            Some(NOW + 1),
            Some(i64::MIN),
        ] {
            assert_eq!(
                estimate([(0., Some(NOW + 1))].into_iter(), at, NOW),
                Unverified
            );
        }
    }
}
