//! MuseBench Windows patch. Validate IMM byte counts before exposing a
//! composition to the editor. A failed query is distinct from cancellation.
use std::ops::Range;

const MAX_BYTES: usize = 1024 * 1024;

fn checked_len(bytes: i32) -> Option<usize> {
    usize::try_from(bytes).ok().filter(|&n| n <= MAX_BYTES)
}

pub(super) fn text(bytes: i32, fill: impl FnOnce(&mut [u16]) -> i32) -> Option<Vec<u16>> {
    let len = checked_len(bytes)?;
    if len % 2 != 0 {
        return None;
    }
    // IMM writes UTF-16. Allocate with u16 alignment and never interpret an
    // unfilled tail as NULs if the composition changed between the calls.
    let mut units = vec![0; len / 2];
    if len != 0 && fill(&mut units) != bytes {
        return None;
    }
    Some(units)
}

pub(super) fn attributes(bytes: i32, fill: impl FnOnce(&mut [u8]) -> i32) -> Option<Vec<u8>> {
    let len = checked_len(bytes)?;
    if len == 0 {
        return None;
    }
    let mut attrs = vec![0; len];
    (fill(&mut attrs) == bytes).then_some(attrs)
}

pub(super) fn caret(units: &[u16], position: i32, attrs: &[u8], input: u8) -> usize {
    let Ok(pos) = usize::try_from(position) else {
        return units.len();
    };
    if pos > units.len() || pos > attrs.len() {
        return units.len();
    }
    if pos > 0
        && pos < units.len()
        && (0xd800..=0xdbff).contains(&units[pos - 1])
        && (0xdc00..=0xdfff).contains(&units[pos])
    {
        return units.len();
    }
    if attrs.get(pos) == Some(&input) || (pos > 0 && attrs[pos - 1] == input) {
        pos
    } else {
        units.len()
    }
}

pub(super) enum Update<'a> {
    Replace(Option<Range<usize>>, &'a str),
    Mark(&'a str, Option<Range<usize>>),
    Ignore,
}

// A missing replacement range means "use the current selection" to GPUI.
// Never pass that sentinel for a cancelled or empty composition.
pub(super) fn update<'a>(
    text: &'a str,
    composing: bool,
    caret: Option<Range<usize>>,
    marked: Option<Range<usize>>,
) -> Update<'a> {
    if text.is_empty() {
        return match marked {
            Some(range) => Update::Replace(Some(range), ""),
            None => Update::Ignore,
        };
    }
    if composing {
        Update::Mark(text, caret)
    } else {
        Update::Replace(None, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_ime_changes_only_the_marked_span() {
        for composing in [true, false] {
            assert!(matches!(update("", composing, None, None), Update::Ignore));
            let Update::Replace(Some(range), "") = update("", composing, None, Some(2..5)) else {
                panic!("marked text was not cancelled")
            };
            assert_eq!(range, 2..5);
        }
        assert!(matches!(
            update("字", false, None, None),
            Update::Replace(None, "字")
        ));
        let Update::Mark("字", Some(range)) = update("字", true, Some(1..1), None) else {
            panic!("missing preedit")
        };
        assert_eq!(range, 1..1);
    }

    #[test]
    fn failed_or_inconsistent_reads_do_not_become_empty_edits() {
        for bytes in [-2, -1, 1, 3, i32::MAX] {
            assert!(text(bytes, |_| panic!("invalid read")).is_none());
        }
        assert_eq!(text(0, |_| unreachable!()), Some(vec![]));
        for read in [-1, 0, 2, 6] {
            assert!(text(4, |_| read).is_none());
            assert!(attributes(4, |_| read).is_none());
        }
        assert!(attributes(-1, |_| unreachable!()).is_none());
        let units = text(4, |buf| {
            buf.copy_from_slice(&[0xd83c, 0xdf19]);
            4
        })
        .unwrap();
        assert_eq!(String::from_utf16(&units).unwrap(), "🌙");
    }

    #[test]
    fn caret_stays_on_valid_utf16_boundaries() {
        let units: Vec<_> = "あ🌙字".encode_utf16().collect();
        let attrs = [0, 0, 0, 1];
        for (pos, want) in [(-1, 4), (0, 0), (1, 1), (2, 4), (3, 3), (4, 4), (10, 4)] {
            assert_eq!(caret(&units, pos, &attrs, 0), want);
        }
        assert_eq!(caret(&units, 1, &[], 0), 4);
    }
}
