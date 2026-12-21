// Whole-file replacements stay in the existing editable buffer. The review is
// a snapshot of the complete draft, including edits not visible on this page.
pub(super) struct ReplacementReview {
    key: Key,
    disk_hash: String,
    before: String,
    query: String,
    replacement: String,
    page: std::ops::Range<usize>,
    pub count: usize,
    pub outside: usize,
    pub bytes: usize,
    pub examples: Vec<String>,
}

fn replacement_size(len: usize, count: usize, query: &str, replacement: &str) -> Result<usize, &'static str> {
    if replacement.len() > 4096 || replacement.bytes().any(|b|matches!(b,0..=8|11..=12|14..=31|127)) {
        return Err("Use replacement text up to 4 KiB without unsupported controls.");
    }
    if query == replacement { return Err("The search and replacement are identical."); }
    let retained = len - count * query.len();
    if replacement.len() > (FILE_BYTES - retained) / count {
        return Err("The resulting file would exceed 5 MiB.");
    }
    Ok(retained + count * replacement.len())
}

fn replacement_excerpt(value: &str) -> String {
    if value.is_empty() { return "(delete match)".into(); }
    let mut chars = value.chars();
    let mut text = chars.by_ref().take(72).collect::<String>();
    if chars.next().is_some() { text.push('…'); }
    format!("{text:?}")
}

impl ReplacementReview {
    pub(super) fn change(&self) -> String {
        format!("{} → {}", replacement_excerpt(&self.query), replacement_excerpt(&self.replacement))
    }
}

impl Buffers {
    pub(super) fn review_replacements(
        &mut self, visible: &str, query: &str, replacement: &str,
    ) -> Result<ReplacementReview, &'static str> {
        if query.is_empty() || query.len() > 4096 {
            return Err("Enter an exact search up to 4 KiB.");
        }
        self.flush(visible)?;
        let active = self.active.as_ref().ok_or("Open a source file first.")?;
        let text = &active.draft.text;
        let page = active.start..active.end;
        let mut count = 0;
        let mut outside = 0;
        let mut first = None;
        let mut off_page = None;
        let mut last = None;
        for (at, _) in text.match_indices(query) {
            let sample = (at, count);
            count += 1;
            first.get_or_insert(sample);
            last = Some(sample);
            if at < page.start || at + query.len() > page.end {
                outside += 1;
                off_page.get_or_insert(sample);
            }
        }
        if count == 0 { return Err("No exact matches in the current file."); }
        let bytes = replacement_size(text.len(), count, query, replacement)?;
        let mut samples: Vec<_> = [first, off_page, last].into_iter().flatten().collect();
        samples.dedup();
        // Keep locations in the source page, but take both sides of each
        // excerpt from the complete, size-checked replacement result.
        let result = text.replace(query, replacement);
        let examples = samples.into_iter().map(|(at, preceding)| {
            let prefix = &text[..at];
            let line = 1 + prefix.bytes().filter(|&b| b == b'\n').count();
            let column = 1 + prefix.rsplit('\n').next().unwrap_or("").chars().count();
            let start = at - preceding * query.len() + preceding * replacement.len();
            let prior = result[..start].chars().rev().take_while(|&c| c != '\n').take(28)
                .collect::<Vec<_>>().into_iter().rev().collect::<String>();
            let after = result[start + replacement.len()..].chars()
                .take_while(|&c| c != '\n').take(28).collect::<String>();
            let location = if at < page.start || at + query.len() > page.end { " \u{b7} outside this page" } else { "" };
            let mut insert = replacement.chars().take(72).collect::<String>();
            if insert.len() < replacement.len() { insert.push('\u{2026}'); }
            let example = format!("{prior}{insert}{after}");
            format!("Line {line}, column {column}{location} \u{b7} {example:?}")
        }).collect();
        Ok(ReplacementReview {
            key: active.key.clone(), disk_hash: active.disk_hash.clone(), before: text.clone(),
            query: query.into(), replacement: replacement.into(), page, count, outside, bytes, examples,
        })
    }

    pub(super) fn apply_reviewed_replacements(
        &mut self, visible: &str, query: &str, replacement: &str, review: &ReplacementReview,
    ) -> Result<SourceHit, &'static str> {
        self.flush(visible)?;
        let active = self.active.as_ref().ok_or("Open a source file first.")?;
        if active.key != review.key || active.disk_hash != review.disk_hash
            || active.draft.text != review.before || (active.start..active.end) != review.page
            || query != review.query || replacement != review.replacement {
            return Err("The draft, page or search changed. Review the replacements again.");
        }
        self.search(visible, 0..0, query, replacement, SourceAction::ReplaceAll)
    }
}

#[cfg(test)]
mod replacement_review_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn sites_replace_review_examples_include_neighboring_changes() {
        for (source, query, replacement, expected) in [
            ("aa", "a", "b", "bb"),
            ("éaa中", "a", "🌿", "é🌿🌿中"),
            ("α🌿🌿β", "🌿", "", "αβ"),
            ("α🌿γ🌿β", "🌿", "x", "αxγxβ"),
        ] {
            let mut buffers = Buffers::default();
            let page = buffers.open("one", "a.css", source.into(), "v1".into(), false);
            let review = buffers.review_replacements(&page, query, replacement).unwrap();
            assert_eq!(review.examples.len(), 2);
            for example in &review.examples {
                assert!(example.ends_with(format!("{expected:?}").as_str()), "{example}");
            }
            assert_eq!(buffers.full(), Some(source));
            buffers.apply_reviewed_replacements(&page, query, replacement, &review).unwrap();
            assert_eq!(buffers.full(), Some(expected));
        }
    }

    #[::core::prelude::v1::test]
    fn sites_replace_review_off_page_example_uses_result_bytes_and_source_location() {
        let mut buffers = Buffers::default();
        let text = format!("{}\naaa", "x".repeat(PAGE_BYTES - 2));
        let page = buffers.open("one", "a.css", text, "v1".into(), false);
        let review = buffers.review_replacements(&page, "a", "🌿").unwrap();
        assert_eq!(review.outside, 2);
        assert_eq!(review.examples[1], "Line 2, column 2 · outside this page · \"🌿🌿🌿\"");
    }

    #[::core::prelude::v1::test]
    fn sites_replace_review_counts_cross_page_matches_and_undo_restores_unsaved_edits() {
        let mut buffers = Buffers::default();
        let original = format!("{}abc\nabc", "x".repeat(PAGE_BYTES - 1));
        let first = buffers.open("one", "index.html", original, "v1".into(), false);
        let visible = first.replacen("xxx", "abc", 1);
        let before = format!("{visible}bc\nabc");
        let review = buffers.review_replacements(&visible, "abc", "🌿").unwrap();
        assert_eq!(review.count, 3);
        assert_eq!(review.outside, 2);
        assert_eq!(review.examples.len(), 3);
        assert_eq!(review.bytes, before.len() + 3);
        assert_eq!(buffers.full(), Some(before.as_str()));
        assert!(!buffers.replacement_available());
        let hit = buffers.apply_reviewed_replacements(&visible, "abc", "🌿", &review).unwrap();
        assert_eq!(buffers.full().unwrap(), before.replace("abc", "🌿"));
        buffers.search(&hit.page, hit.selection, "", "", SourceAction::Undo).unwrap();
        assert_eq!(buffers.full(), Some(before.as_str()));
    }

    #[::core::prelude::v1::test]
    fn sites_replace_review_rejects_changed_inputs_file_or_draft() {
        let mut buffers = Buffers::default();
        let file = buffers.open("one", "a.css", "a a".into(), "v1".into(), false);
        let review = buffers.review_replacements(&file, "a", "").unwrap();
        assert!(buffers.apply_reviewed_replacements(&file, "a", "b", &review).is_err());
        assert!(buffers.apply_reviewed_replacements(&file, "b", "", &review).is_err());
        assert!(buffers.apply_reviewed_replacements("a edited", "a", "", &review).is_err());
        assert_eq!(buffers.full(), Some("a edited"));
        buffers.open("two", "a.css", file.clone(), "v1".into(), false);
        assert!(buffers.apply_reviewed_replacements(&file, "a", "", &review).is_err());
        assert_eq!(buffers.full(), Some("a a"));
    }

    #[::core::prelude::v1::test]
    fn sites_replace_review_limits_growth_and_supports_nonoverlapping_deletions() {
        let mut buffers = Buffers::default();
        let visible = buffers.open("one", "a.css", "a".repeat(PAGE_BYTES + 1), "v1".into(), false);
        assert!(buffers.review_replacements(&visible, "a", &"b".repeat(4096)).is_err());
        assert!(buffers.review_replacements(&visible, "", "").is_err());
        assert!(buffers.review_replacements(&visible, "a", "a").is_err());
        let review = buffers.review_replacements(&visible, "aa", "").unwrap();
        assert_eq!(review.bytes, 1);
        let last = buffers.page(&visible, true).unwrap();
        assert!(buffers.apply_reviewed_replacements(&last, "aa", "", &review).is_err());
        let review = buffers.review_replacements(&last, "aa", "").unwrap();
        buffers.apply_reviewed_replacements(&last, "aa", "", &review).unwrap();
        assert_eq!(buffers.full(), Some("a"));
    }
}
