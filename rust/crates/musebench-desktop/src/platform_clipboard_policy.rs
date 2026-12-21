//! Clipboard policy executes while the native adapter holds one clipboard lock.
//! Foreign contents are never overwritten. This probe has no recovery storage.
pub trait EmptyClipboardProbe {
    fn formats(&mut self) -> Option<u32>;
    fn clear(&mut self) -> bool;
    fn write_synthetic(&mut self) -> bool;
    fn synthetic_matches(&mut self) -> bool;
}
#[derive(Debug, PartialEq, Eq)]
pub enum ClipboardOutcome {
    Completed,
    Unavailable,
    FailedRestored,
    Unknown,
}
pub fn probe(api: &mut impl EmptyClipboardProbe) -> ClipboardOutcome {
    if api.formats() != Some(0) || api.formats() != Some(0) {
        return ClipboardOutcome::Unavailable;
    }
    if !api.clear() {
        return ClipboardOutcome::Unavailable;
    }
    if !api.write_synthetic() {
        return if api.formats() == Some(0) {
            ClipboardOutcome::FailedRestored
        } else {
            ClipboardOutcome::Unknown
        };
    }
    // Even with the native lock held, do not clear any contents that cannot be
    // identified as this probe's own exact synthetic publication.
    if !api.synthetic_matches() || !api.clear() {
        return ClipboardOutcome::Unknown;
    }
    ClipboardOutcome::Completed
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    struct Api {
        formats: VecDeque<Option<u32>>,
        clears: VecDeque<bool>,
        write: bool,
        matches: bool,
        mutations: usize,
        clear_calls: usize,
    }
    impl Api {
        fn new() -> Self {
            Self {
                formats: VecDeque::from([Some(0), Some(0)]),
                clears: VecDeque::from([true, true]),
                write: true,
                matches: true,
                mutations: 0,
                clear_calls: 0,
            }
        }
    }
    impl EmptyClipboardProbe for Api {
        fn formats(&mut self) -> Option<u32> {
            self.formats.pop_front().flatten()
        }
        fn clear(&mut self) -> bool {
            self.mutations += 1;
            self.clear_calls += 1;
            self.clears.pop_front().unwrap_or(false)
        }
        fn write_synthetic(&mut self) -> bool {
            self.mutations += 1;
            self.write
        }
        fn synthetic_matches(&mut self) -> bool {
            self.matches
        }
    }
    #[test]
    fn existing_formats_never_mutate() {
        let mut api = Api::new();
        api.formats = VecDeque::from([Some(1)]);
        assert_eq!(probe(&mut api), ClipboardOutcome::Unavailable);
        assert_eq!(api.mutations, 0);
    }
    #[test]
    fn foreign_change_before_first_mutation_never_clears() {
        let mut api = Api::new();
        api.formats = VecDeque::from([Some(0), Some(2)]);
        assert_eq!(probe(&mut api), ClipboardOutcome::Unavailable);
        assert_eq!(api.mutations, 0);
    }
    #[test]
    fn inventory_failure_never_mutates() {
        let mut api = Api::new();
        api.formats = VecDeque::from([None]);
        assert_eq!(probe(&mut api), ClipboardOutcome::Unavailable);
        assert_eq!(api.mutations, 0);
    }
    #[test]
    fn second_empty_failure_reports_unknown_without_any_prior_content_snapshot() {
        let mut api = Api::new();
        api.clears = VecDeque::from([true, false]);
        assert_eq!(probe(&mut api), ClipboardOutcome::Unknown);
        assert_eq!(api.clear_calls, 2);
    }
    #[test]
    fn unexpected_postpublish_content_is_not_cleared() {
        let mut api = Api::new();
        api.matches = false;
        assert_eq!(probe(&mut api), ClipboardOutcome::Unknown);
        assert_eq!(api.clear_calls, 1);
    }
    #[test]
    fn failed_publish_with_empty_clipboard_is_restored_failure() {
        let mut api = Api::new();
        api.write = false;
        api.formats.push_back(Some(0));
        assert_eq!(probe(&mut api), ClipboardOutcome::FailedRestored);
        assert_eq!(api.clear_calls, 1);
    }
    #[test]
    fn failed_publish_with_unknown_formats_never_clears_them() {
        let mut api = Api::new();
        api.write = false;
        api.formats.push_back(Some(1));
        assert_eq!(probe(&mut api), ClipboardOutcome::Unknown);
        assert_eq!(api.clear_calls, 1);
    }
    #[test]
    fn initially_empty_success_roundtrips_then_restores_empty() {
        let mut api = Api::new();
        assert_eq!(probe(&mut api), ClipboardOutcome::Completed);
        assert_eq!(api.mutations, 3);
    }
}
