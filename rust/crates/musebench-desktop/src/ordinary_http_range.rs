#[derive(Debug, PartialEq, Eq)]
pub(crate) enum OrdinaryRange {
    Full,
    Partial(usize, usize),
    Unsatisfiable,
}
/// Single byte range only; endpoints are inclusive and bounded to the held bytes.
pub(crate) fn ordinary_range(value: Option<&str>, len: usize) -> OrdinaryRange {
    let Some(value) = value else {
        return OrdinaryRange::Full;
    };
    let Some(range) = value.strip_prefix("bytes=") else {
        return OrdinaryRange::Unsatisfiable;
    };
    let Some((first, last)) = range.split_once('-') else {
        return OrdinaryRange::Unsatisfiable;
    };
    if len == 0 || range.contains(',') || (first.is_empty() && last.is_empty()) {
        return OrdinaryRange::Unsatisfiable;
    }
    let number = |text: &str| {
        if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
            Some(text.bytes().fold(0usize, |n, b| n.saturating_mul(10).saturating_add(usize::from(b - b'0'))))
        } else {
            None
        }
    };
    if first.is_empty() {
        let Some(suffix) = number(last).filter(|n| *n > 0) else {
            return OrdinaryRange::Unsatisfiable;
        };
        return OrdinaryRange::Partial(len.saturating_sub(suffix), len - 1);
    }
    let Some(start) = number(first).filter(|n| *n < len) else {
        return OrdinaryRange::Unsatisfiable;
    };
    let end = if last.is_empty() {
        len - 1
    } else {
        let Some(end) = number(last).filter(|n| *n >= start) else {
            return OrdinaryRange::Unsatisfiable;
        };
        end.min(len - 1)
    };
    OrdinaryRange::Partial(start, end)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn oversized_range_endpoints_are_bounded() {
    let huge = "999999999999999999999999999999999999999999999999999999";
    assert_eq!(ordinary_range(Some(&format!("bytes=2-{huge}")), 10), OrdinaryRange::Partial(2, 9));
    assert_eq!(ordinary_range(Some(&format!("bytes=-{huge}")), 10), OrdinaryRange::Partial(0, 9));
    assert_eq!(ordinary_range(Some(&format!("bytes={huge}-")), 10), OrdinaryRange::Unsatisfiable);
    assert_eq!(ordinary_range(Some("bytes=2-1"), 10), OrdinaryRange::Unsatisfiable);
    assert_eq!(ordinary_range(Some("bytes=-0"), 10), OrdinaryRange::Unsatisfiable);
    assert_eq!(ordinary_range(Some("bytes=2-1x"), 10), OrdinaryRange::Unsatisfiable);
}
