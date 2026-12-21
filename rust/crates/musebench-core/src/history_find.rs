//! Original Code history literal search, including contextual lowercase and
//! offsets in the original UTF-16 string when lowercase expands a character.
#[path = "history_case_data.rs"]
mod case_data;

fn lookup<T: Copy + Default>(ranges: &[(u32, u32, T)], ch: char) -> T {
    let cp = ch as u32;
    ranges.get(ranges.partition_point(|&(_, end, _)| end < cp))
        .filter(|&&(start, _, _)| start <= cp)
        .map_or_else(T::default, |&(_, _, value)| value)
}

struct Folded {
    text: String,
    // Each original scalar starts at these (folded UTF-8 byte, original UTF-16
    // unit) positions. The final sentinel maps the end of the whole string.
    positions: Vec<(usize, usize)>,
}

impl Folded {
    fn new(text: &str, record_offsets: bool) -> Self {
        if text.is_ascii() {
            return Self { text: text.to_ascii_lowercase(), positions: Vec::new() };
        }
        let mut folded = String::with_capacity(text.len());
        let mut positions = Vec::new();
        let mut units = 0;
        let mut preceding_cased = false;
        let mut chars = text.chars();
        while let Some(ch) = chars.next() {
            if record_offsets {
                positions.push((folded.len(), units));
                units += ch.len_utf16();
            }
            match ch {
                'İ' => folded.push_str("i\u{307}"),
                'Σ' if preceding_cased && !chars.clone().map(|next| lookup(case_data::CONTEXT, next))
                    .find(|&property| property != 1).is_some_and(|property| property == 2) =>
                    folded.push('ς'),
                _ => {
                    let delta = lookup(case_data::LOWER, ch);
                    let value = (ch as u32).wrapping_add_signed(delta);
                    folded.push(char::from_u32(value).expect("valid Unicode case table"));
                }
            }
            match lookup(case_data::CONTEXT, ch) {
                1 => (),
                2 => preceding_cased = true,
                _ => preceding_cased = false,
            }
        }
        if record_offsets { positions.push((folded.len(), units)); }
        Self { text: folded, positions }
    }

    fn original_range(&self, start: usize, end: usize) -> (usize, usize) {
        if self.positions.is_empty() { return (start, end - start); }
        let first = self.positions.partition_point(|&(offset, _)| offset <= start) - 1;
        let last = self.positions.partition_point(|&(offset, _)| offset < end);
        let origin = self.positions[first].1;
        (origin, self.positions[last].1 - origin)
    }
}

pub struct LiteralQuery(String);

/// ECMAScript default Unicode lowercase, without allocating offset tables.
pub fn js_lowercase(text: &str) -> String {
    Folded::new(text, false).text
}

/// Index tokens from the original chat-history store (Unicode 16 letters, numbers and underscore).
pub fn history_terms(text: &str) -> std::collections::BTreeSet<String> {
    use std::sync::LazyLock;
    static TERMS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[\p{L}\p{N}_]+").expect("original history term syntax"));
    TERMS.find_iter(&js_lowercase(text))
        .map(|term| term.as_str().to_owned())
        .collect()
}

impl LiteralQuery {

    /// Count non-overlapping occurrences without storing offsets per match.
    pub fn count(&self, text: &str) -> usize {
        Folded::new(text, false).text.match_indices(&self.0).count()
    }

    /// Return a zero-based occurrence as a span in the original UTF-16 text.
    pub fn occurrence(&self, text: &str, index: usize) -> Option<(usize, usize)> {
        let folded = Folded::new(text, true);
        let (start, matched) = folded.text.match_indices(&self.0).nth(index)?;
        Some(folded.original_range(start, start + matched.len()))
    }

    pub fn contains(&self, text: &str) -> bool {
        Folded::new(text, false).text.contains(&self.0)
    }

    pub fn new(query: &str) -> Option<Self> {
        (1..=500).contains(&query.encode_utf16().count())
            .then(|| Self(Folded::new(query, false).text))
    }
    pub fn matches_span(&self, text: &str, offset: usize, length: usize) -> bool {
        let folded = Folded::new(text, true);
        // The excerpt can begin after a previous non-overlapping hit. Search
        // from the reviewed scalar's folded start, rather than the excerpt's
        // start, so a repeated pattern cannot shift the match phase.
        let start = if folded.positions.is_empty() {
            offset
        } else {
            let index = folded.positions.partition_point(|&(_, units)| units < offset);
            let Some(&(byte, units)) = folded.positions.get(index) else { return false };
            if units != offset { return false; }
            byte
        };
        let Some(tail) = folded.text.get(start..) else { return false };
        tail.find(&self.0).is_some_and(|index| {
            let byte = start + index;
            folded.original_range(byte, byte + self.0.len()) == (offset, length)
        })
    }

    /// None means the supplied cursor no longer names a match. A valid cursor
    /// with no remaining match in this message returns Some(None).
    pub fn find(&self, text: &str, forward: bool, cursor: Option<usize>)
        -> Option<Option<(usize, usize)>> {
        let folded = Folded::new(text, true);
        let mut valid = cursor.is_none();
        let mut choice = None;
        for (start, matched) in folded.text.match_indices(&self.0) {
            let found = folded.original_range(start, start + matched.len());
            if Some(found.0) == cursor { valid = true; }
            if forward && cursor.is_none_or(|offset| found.0 > offset) {
                choice = Some(found);
                break;
            }
            if !forward {
                if cursor.is_some_and(|offset| found.0 >= offset) { break; }
                choice = Some(found);
            }
        }
        valid.then_some(choice)
    }
}

/// JavaScript slice can bisect a surrogate pair. That representation requires
/// the original compatibility reader when the protocol cannot carry it.
pub fn excerpt(text: &str, offset: usize) -> Option<(usize, String)> {
    let start = offset.saturating_sub(300);
    let units: Vec<_> = text.encode_utf16().skip(start).take(1200).collect();
    Some((start, String::from_utf16(&units).ok()?))
}

#[cfg(test)]
mod offset_tests {
    use super::*;

    #[test]
    fn generated_lowercase_ranges_map_scalars_to_scalars() {
        let mut previous_end = None;
        for &(start, end, delta) in case_data::LOWER {
            assert!(start <= end && end <= 0x10ffff);
            assert!(previous_end.is_none_or(|previous| previous < start));
            for value in start..=end {
                if char::from_u32(value).is_some() {
                    assert!(char::from_u32(value.wrapping_add_signed(delta)).is_some(), "invalid mapping at {value:x}");
                }
            }
            previous_end = Some(end);
        }
    }

    #[test]
    fn original_range_keeps_large_offsets() {
        let Ok(large) = usize::try_from(u64::from(u32::MAX) + 1) else { return; };
        let folded = Folded { text: String::new(), positions: vec![(0, 0), (large, large), (large + 1, large + 1)] };
        assert_eq!(folded.original_range(large, large + 1), (large, 1));
    }

    #[test]
    fn expanded_lowercase_maps_to_original_utf16() {
        let query = LiteralQuery::new("i\u{307}").unwrap();
        assert_eq!(query.occurrence("😀İ", 0), Some((2, 1)));
        assert!(query.matches_span("😀İ", 2, 1));
    }
}
