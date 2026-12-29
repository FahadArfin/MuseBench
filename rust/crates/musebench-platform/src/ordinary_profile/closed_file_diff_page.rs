// Keep one review page in memory. A single source line can span pages,
// including the final line of a minified or generated file.
const PAGE_ROWS: usize = 120;
const SEGMENT: usize = 240;

struct DisplayPage {
    requested: usize,
    rows: usize,
    text: String,
    full: bool,
    annotate_crlf: bool,
}

impl DisplayPage {
    fn wants_row(&self) -> bool { self.rows / PAGE_ROWS == self.requested }

    fn row(&mut self, line: &str) {
        if !self.text.is_empty() { self.text.push('\n'); }
        self.text.push_str(line);
    }

    fn line(&mut self, old: Option<usize>, new: Option<usize>, source: &str) {
        if source.len() <= SEGMENT && !self.wants_row() {
            self.rows += 1;
            return;
        }
        let sign = if old.is_none() { '+' } else if new.is_none() { '-' } else { ' ' };
        let mut text = source.strip_suffix("\r\n").or_else(|| source.strip_suffix('\n')).unwrap_or(source);
        let mut continued = false;
        loop {
            let split = if text.len() <= SEGMENT { text.len() }
            else if text.as_bytes()[..SEGMENT].is_ascii() { SEGMENT }
            else {
                text.char_indices().nth(SEGMENT).map_or(text.len(), |(at, _)| at)
            };
            let (part, rest) = text.split_at(split);
            if self.wants_row() {
                let number = |v: Option<usize>| v.map(|i| (i + 1).to_string()).unwrap_or_default();
                let left = number(old);
                let right = number(new);
                let arrow = if continued { "↳ " } else { "" };
                let ending = if !rest.is_empty() { "" }
                    else if !source.ends_with('\n') { "  ⟨no final newline⟩" }
                    else if self.annotate_crlf && source.ends_with("\r\n") { "  ⟨CRLF⟩" }
                    else if self.annotate_crlf { "  ⟨LF⟩" }
                    else { "" };
                // A bare CR is file content, not a request to move the display
                // cursor. Keep it visible instead of emitting a control byte.
                let visible = part.replace('\r', "⟨CR⟩");
                self.row(&format!("{left:>7} {right:>7} {sign} {arrow}{visible}{ending}"));
            }
            self.rows += 1;
            if rest.is_empty() { break; }
            text = rest;
            continued = true;
        }
    }

    fn context(&mut self, left: &Lines<'_>, old: usize, new: usize, count: usize, last: bool) {
        let head = if self.full { count } else if old == 0 && new == 0 { 0 } else { count.min(3) };
        let tail = if last { count } else { count.saturating_sub(3).max(head) };
        for i in 0..head { self.line(Some(old + i), Some(new + i), left.get(old + i)); }
        if tail > head {
            if self.wants_row() { self.row(&format!("                ⋯ {} unchanged lines", tail - head)); }
            self.rows += 1;
        }
        for i in tail..count { self.line(Some(old + i), Some(new + i), left.get(old + i)); }
    }
}

// Recover the start of each edit in reverse order. Unchanged runs stay
// implicit, so the number of stored edits is bounded by the trace budget.
fn edits(trace: &[Vec<i32>], mut x: usize, mut y: usize) -> Vec<(usize, usize, bool)> {
    let mut edits = Vec::with_capacity(trace.len());
    for distance in (1..=trace.len()).rev() {
        let previous = &trace[distance - 1];
        let i = (x + distance - y) / 2;
        let added = i == 0 || (i != distance && previous[i - 1] < previous[i]);
        let prev_x = previous[if added { i } else { i - 1 }] as usize;
        let equal = x - prev_x - usize::from(!added);
        x = prev_x;
        y -= equal + usize::from(added);
        edits.push((x, y, added));
    }
    edits
}

impl super::reports::OrdinarySavedReports {
    pub fn diff_page(
        before: &str, after: &str, page: usize, full: bool,
    ) -> (String, usize, Option<(u64, u64, bool, usize)>) {
        Self::diff_page_with_hunks(before, after, page, full, &mut Vec::new())
    }

    /// Zero-based (page, visible row) for each first edit. Compute these in the
    /// same pass as pagination so wrapped Unicode lines and folds count exactly.
    pub fn diff_page_with_hunks(
        before: &str, after: &str, page: usize, full: bool, starts: &mut Vec<(usize, usize)>,
    ) -> (String, usize, Option<(u64, u64, bool, usize)>) {
        starts.clear();
        if before.len() > DIFF_LIMIT || after.len() > DIFF_LIMIT {
            return ("Open Before or After to read this file in pages.".into(), 1, None);
        }
        let left = Lines::new(before);
        let right = Lines::new(after);
        let (prefix, suffix) = left.common_ends(&right);
        let mut trace = Vec::new();
        let (added, removed, approximate) = compare(&left, &right, prefix, suffix, Some(&mut trace));
        // Show line-ending markers only if both styles actually occur.
        // Uniform CRLF is the default for many Windows checkouts.
        let mixed_endings = (before.contains("\r\n") || after.contains("\r\n"))
            && [before, after].iter().any(|text|text.split_inclusive('\n')
                .any(|line|line.ends_with('\n') && !line.ends_with("\r\n")));
        let mut body = DisplayPage {
            requested: page, rows: 0, text: String::new(), full,
            annotate_crlf: mixed_endings,
        };
        if added == 0 && removed == 0 && !full {
            body.row("The captured text is identical.");
            body.rows = 1;
        } else if approximate || trace.is_empty() {
            // A failed traversal never produces a partial result. The entire
            // changed middle remains available with explicitly estimated counts.
            body.context(&left, 0, 0, prefix, false);
            if added != 0 || removed != 0 {
                starts.push((body.rows / PAGE_ROWS, body.rows % PAGE_ROWS));
            }
            for i in prefix..left.len() - suffix { body.line(Some(i), None, left.get(i)); }
            for i in prefix..right.len() - suffix { body.line(None, Some(i), right.get(i)); }
            body.context(&left, left.len() - suffix, right.len() - suffix, suffix, true);
        } else {
            let (mut old, mut new) = (0, 0);
            for (x, y, insert) in edits(&trace, left.len() - prefix - suffix, right.len() - prefix - suffix)
                .into_iter().rev()
            {
                body.context(&left, old, new, prefix + x - old, false);
                // Two edits belong to one hunk when their three-line contexts touch.
                if starts.is_empty() || prefix + x - old > 6 {
                    starts.push((body.rows / PAGE_ROWS, body.rows % PAGE_ROWS));
                }
                old = prefix + x;
                new = prefix + y;
                if insert {
                    body.line(None, Some(new), right.get(new));
                    new += 1;
                } else {
                    body.line(Some(old), None, left.get(old));
                    old += 1;
                }
            }
            body.context(&left, old, new, left.len() - old, true);
        }
        let pages = body.rows.div_ceil(PAGE_ROWS).max(1);
        if page >= pages { starts.clear(); return ("This comparison page is unavailable.".into(), pages, None); }
        (body.text, pages, Some((added as u64, removed as u64, approximate, body.rows)))
    }
}

#[cfg(test)]
mod diff_ending_tests {
    use super::super::reports::OrdinarySavedReports;

    #[test]
    fn segment_counts_characters_across_ascii_and_unicode_boundaries() {
        for n in [super::SEGMENT - 1, super::SEGMENT] {
            let mut page = super::DisplayPage {
                requested: 0, rows: 0, text: String::new(), full: true, annotate_crlf: false,
            };
            let line = format!("{}🧭tail\n", "x".repeat(n));
            page.line(None, Some(0), &line);
            assert_eq!(page.rows, 2);
            let tail = if n == super::SEGMENT { "🧭tail" } else { "tail" };
            assert!(page.text.ends_with(&format!("↳ {tail}")));
        }
    }

    #[::core::prelude::v1::test]
    fn uniform_windows_endings_do_not_obscure_the_review() {
        let mut starts=Vec::new();
        let (text,_,counts)=OrdinarySavedReports::diff_page_with_hunks("a\r\nb\r\n","a\r\nc\r\n",0,false,&mut starts);
        assert!(!text.contains("⟨CRLF⟩"));
        assert_eq!(counts.map(|(a,d,_,_)|(a,d)),Some((1,1)));
        let (text,_,_)=OrdinarySavedReports::diff_page_with_hunks("a\r\nb\n","a\r\nc\r\n",0,false,&mut starts);
        assert!(text.contains("⟨CRLF⟩") && text.contains("⟨LF⟩"));
    }

    #[::core::prelude::v1::test]
    fn line_endings_and_missing_final_newline_are_visible_and_counted() {
        let mut hunks = Vec::new();
        let (body,_,counts) = OrdinarySavedReports::diff_page_with_hunks("a\r\n", "a\n", 0, false, &mut hunks);
        assert_eq!(counts.map(|(a,b,approx,_)|(a,b,approx)), Some((1,1,false)));
        assert!(body.contains("⟨CRLF⟩") && body.contains("⟨LF⟩"));
        let (body,_,counts) = OrdinarySavedReports::diff_page_with_hunks("a\n", "a", 0, false, &mut hunks);
        assert_eq!(counts.map(|(a,b,approx,_)|(a,b,approx)), Some((1,1,false)));
        assert!(body.contains("⟨no final newline⟩"));
        let (body,_,counts) = OrdinarySavedReports::diff_page_with_hunks("a\rb\n", "a\rc\n", 0, false, &mut hunks);
        assert_eq!(counts.map(|(a,b,approx,_)|(a,b,approx)), Some((1,1,false)));
        assert!(body.contains("a⟨CR⟩b") && body.contains("a⟨CR⟩c") && !body.contains('\r'));
    }
}
