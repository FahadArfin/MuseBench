struct HunkNavigation {
    scroll: ScrollHandle,
    starts: Vec<(usize, usize)>,
    page: usize,
    selected: Option<usize>,
    pending: Option<(usize, usize, usize)>,
}

impl Default for HunkNavigation {
    fn default() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            starts: Vec::new(),
            page: 0,
            selected: None,
            pending: None,
        }
    }
}

impl HunkNavigation {
    fn loaded(&mut self, stats: Option<DiffStats>) {
        let pending = self.pending.take();
        *self = Self::default();
        let Some(stats) = stats else { return };
        self.page = stats.page;
        self.starts = stats.starts;
        if let Some((index, page, row)) = pending {
            if self.page == page && self.starts.get(index) == Some(&(page, row)) {
                self.focus(index, row);
            }
        }
    }

    fn focus(&mut self, index: usize, row: usize) {
        self.selected = Some(index);
        // Child zero is the fixed old/new gutter heading.
        self.scroll.scroll_to_top_of_item(row + 1);
    }

    fn jump(&mut self, target: usize) -> Option<usize> {
        let &(page, row) = self.starts.get(target)?;
        if self.page == page {
            self.focus(target, row);
            None
        } else {
            self.pending = Some((target, page, row));
            Some(page)
        }
    }

    fn neighbors(&self) -> (Option<usize>, Option<usize>) {
        let position = self.selected.unwrap_or_else(|| self.starts.partition_point(|&(page, _)| page < self.page));
        let next = position + usize::from(self.selected.is_some());
        (position.checked_sub(1), (next < self.starts.len()).then_some(next))
    }
}

impl ChangeBrowser {
    pub(super) fn track_diff_scroll(&self, body: Stateful<Div>) -> Stateful<Div> {
        if self.diff_rows.is_some() { body.track_scroll(&self.hunks.scroll) } else { body }
    }
}

fn hunk_controls(b: &ChangeBrowser, i: usize, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
    let mut row = div().flex().flex_wrap().items_center().gap_1();
    let h = &b.hunks;
    let count = h.starts.len();
    if count == 0 { return row; }
    let status = match h.selected {
        Some(index) => format!("Hunk {} of {count} · page {}, row {}", index + 1, h.page + 1, h.starts[index].1 + 1),
        None if count == 1 => "1 hunk".into(),
        None => format!("{count} hunks"),
    };
    row = row.child(div().id(b.id("hunks")).role(Role::Status).aria_label(status.clone()).child(status));
    let (previous, next) = h.neighbors();
    for (id, label, target) in [
        ("hunk.previous", "Previous hunk", previous),
        ("hunk.next", if h.selected.is_none() && next == Some(0) { "First hunk" } else { "Next hunk" }, next),
    ] {
        row = row.child(change_button(b, id, label.into(), ChangeAction::Hunk(i, target.unwrap_or(0)),
            busy || target.is_none(), cx));
    }
    row
}

#[cfg(test)]
mod hunk_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn diff_hunks_keep_three_line_context_groups_and_original_pages() {
        let before = (0..28).map(|i| format!("line {i}\n")).collect::<String>();
        let after = before.replace("line 1\n", "a\n").replace("line 8\n", "b\n").replace("line 16\n", "c\n");
        for full in [false, true] {
            let (text, pages, stats) = summarize_diff(&before, &after, 0, full);
            let stats = stats.unwrap();
            assert_eq!(stats.starts.len(), 2);
            assert_eq!(stats.starts[0], (0, 1));
            let original = OrdinarySavedReports::diff_page(&before, &after, 0, full);
            assert_eq!((text, pages, Some(stats.counts)), original);
        }
    }

    #[::core::prelude::v1::test]
    fn diff_hunks_count_wrapped_rows_and_reject_stale_page_destinations() {
        let before = format!("old\n{}\n1\n2\n3\n4\n5\n6\nend\n", "x".repeat(240 * 125));
        let after = before.replace("old", "new").replace("end", "last");
        let (_, _, stats) = summarize_diff(&before, &after, 0, true);
        let mut h = HunkNavigation::default();
        h.loaded(stats);
        assert_eq!(h.starts, [(0, 0), (1, 13)]);
        assert_eq!(h.neighbors(), (None, Some(0)));
        assert_eq!(h.jump(0), None);
        assert_eq!(h.neighbors(), (None, Some(1)));
        assert_eq!(h.jump(1), Some(1));
        h.loaded(summarize_diff(&before, &after, 1, true).2);
        assert_eq!(h.selected, Some(1));
        assert_eq!(h.neighbors(), (Some(0), None));
        assert_eq!(h.jump(0), Some(0));
        h.loaded(summarize_diff("x", "x", 0, true).2);
        assert_eq!(h.selected, None);
        assert_eq!(h.neighbors(), (None, None));
    }
}
