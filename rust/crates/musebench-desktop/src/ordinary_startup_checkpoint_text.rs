use musebench_platform::ordinary_profile::SavedReportView as CheckpointView;

#[derive(Clone, Copy)]
struct CheckpointTextRequest {
    index: usize,
    view: CheckpointView,
    page: usize,
    full: bool,
}
impl CheckpointTextRequest {
    fn new(index: usize) -> Self {
        Self { index, view: CheckpointView::Changes, page: 0, full: false }
    }
}

struct CheckpointTextPage {
    request: CheckpointTextRequest,
    body: String,
    pages: usize,
    counts: Option<(u64, u64, bool, usize)>,
}

// Show source as plain text. Reveal controls that can reorder a path or
// visually move source across a diff marker. Keep tabs and line boundaries.
fn checkpoint_literal(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if (c.is_control() && !matches!(c, '\n' | '\t'))
            || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}' | '\u{feff}')
        {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

// Navigate only files that the same review can compare; do not change the
// independently selected restore set.
fn checkpoint_file_neighbors(paths: &[musebench_platform::ordinary_profile::SavedCheckpointPath], index: usize) -> (Option<usize>,Option<usize>) {
    if index >= paths.len() { return (None,None); }
    let previous = (0..index).rev().find(|i| paths[*i].restorable);
    let next = (index+1..paths.len()).find(|i| paths[*i].restorable);
    (previous,next)
}

#[cfg(test)]
mod checkpoint_file_navigation_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn literal_preserves_boundaries_and_exposes_controls() {
        assert_eq!(checkpoint_literal("a\t\n\r\0\u{202e}z"), "a\t\n\\r\\u{0}\\u{202e}z");
        assert_eq!(checkpoint_literal(""), "");
        let controls = "\0".repeat(2 * 1024 * 1024);
        let shown = checkpoint_literal(&controls);
        assert_eq!(shown.len(), controls.len() * 5);
        assert!(shown.as_bytes().chunks_exact(5).all(|escape| escape == b"\\u{0}"));
    }
    #[::core::prelude::v1::test]
    fn skips_unavailable_files_and_stops_at_review_boundaries() {
        use musebench_platform::ordinary_profile::SavedCheckpointPath;
        let paths = [("a",true),("binary",false),("b",true)].map(|(path,restorable)| SavedCheckpointPath {
            path:path.into(), change:"Replace".into(), restorable
        });
        assert_eq!(checkpoint_file_neighbors(&paths,0),(None,Some(2)));
        assert_eq!(checkpoint_file_neighbors(&paths,2),(Some(0),None));
        assert_eq!(checkpoint_file_neighbors(&paths,3),(None,None));
        assert_eq!(checkpoint_file_neighbors(&[],0),(None,None));
    }
}

impl OrdinaryStartupView {
    fn read_checkpoint_text(
        &mut self,
        request: CheckpointTextRequest,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = self.checkpoint_owner() else { return };
        if self.busy() || self.workspace_read_pending() || self.checkpoints.writing || self.checkpoints.confirming.is_some()
            || self.checkpoints.owner.as_ref() != Some(&owner)
            || !self.allow_native_navigation(w, cx)
        {
            return;
        }
        let Some(review) = self.checkpoints.review.take() else { return };
        let pane = self.checkpoints.live.clone();
        self.checkpoints.comparison = None;
        self.checkpoints.notice = "Verifying the current file and saved checkpoint…".into();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            let result = review.read_text_page(
                request.index, request.view, request.page, request.full,
                Instant::now() + Duration::from_secs(35),
            ).map(|(body, pages, counts)| CheckpointTextPage {
                request, body: checkpoint_literal(&body), pages, counts,
            });
            (review, result)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (review, result) = job.await;
            let _ = this.update(cx, |this, cx| {
                // A late read must not clear a newer checkpoint pane's loading state.
                if !Arc::ptr_eq(&this.checkpoints.live, &pane) { return; }
                this.loading = false;
                if this.checkpoint_owner().as_ref() == Some(&owner)
                    && this.checkpoints.owner.as_ref() == Some(&owner)
                {
                    this.checkpoints.review = Some(review);
                    match result {
                        Ok(page) => {
                            this.checkpoints.comparison = Some(page);
                            this.checkpoints.notice.clear();
                        }
                        Err(_) => {
                            this.checkpoints.notice = "The file or checkpoint could not be verified. Reopen the checkpoint to compare again.".into();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn checkpoint_text_button(
        &self,
        id: String,
        label: &'static str,
        request: CheckpointTextRequest,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let pane = self.checkpoints.live.clone();
        Button::new(SharedString::from(format!("ordinary.saved.checkpoints.text.{id}")))
            .label(label)
            .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                if Arc::ptr_eq(&pane, &this.checkpoints.live) {
                    this.read_checkpoint_text(request, w, cx);
                }
            }))
    }

    fn checkpoint_text_panel(
        &self,
        mut panel: Div,
        review: &Review,
        text: &CheckpointTextPage,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let request = text.request;
        let Some(entry) = review.paths.get(request.index) else { return panel };
        let path = checkpoint_literal(&entry.path);
        let selected = if self.checkpoints.selected.contains(&entry.path) {
            "Selected for restore"
        } else {
            "Not selected for restore"
        };
        panel = panel.child(format!("{} {} · {selected}", entry.change, path))
            .child(format!(
                "Before · current project {:.12}    After · saved checkpoint {:.12}",
                review.revision,
                review.checkpoint_revision(),
            ));
        let (previous_file,next_file) = checkpoint_file_neighbors(&review.paths,request.index);
        let mut files = div().flex().flex_wrap().gap_2();
        for (id,label,target) in [
            ("previous-file", "Previous comparable file", previous_file),
            ("next-file", "Next comparable file", next_file),
        ] {
            let pane = self.checkpoints.live.clone();
            let revision = review.revision.clone();
            let checkpoint = review.checkpoint_revision().to_owned();
            let current_path = entry.path.clone();
            let target_path = target.and_then(|i|review.paths.get(i)).map(|p|p.path.clone());
            files = files.child(Button::new(SharedString::from(format!("ordinary.saved.checkpoints.text.{id}")))
                .label(label).on_activate(busy || target.is_none(), cx.listener(move |this,_,w,cx| {
                    if !Arc::ptr_eq(&pane,&this.checkpoints.live)
                        || this.checkpoints.comparison.as_ref().is_none_or(|page| page.request.index != request.index)
                        || this.checkpoints.review.as_ref().is_none_or(|r| r.revision != revision
                            || r.checkpoint_revision() != checkpoint
                            || r.paths.get(request.index).is_none_or(|p| p.path != current_path)
                            || target.and_then(|i|r.paths.get(i)).is_none_or(|p| !p.restorable || Some(&p.path) != target_path.as_ref())) { return; }
                    if let Some(index) = target { this.read_checkpoint_text(CheckpointTextRequest::new(index),w,cx); }
                })));
        }
        panel = panel.child(files);
        let mut views = div().flex().flex_wrap().gap_2();
        for (id, label, view) in [
            ("diff", "Changes", CheckpointView::Changes),
            ("current", "Before · current", CheckpointView::Before),
            ("saved", "After · checkpoint", CheckpointView::After),
        ] {
            views = views.child(self.checkpoint_text_button(
                id.into(), label, CheckpointTextRequest { view, page: 0, ..request },
                busy || request.view == view, cx,
            ));
        }
        if let Some((added, removed, estimated, _)) = text.counts {
            let qualifier = if estimated { "Estimated · " } else { "" };
            views = views.child(self.checkpoint_text_button(
                "context".into(),
                if request.full { "Collapse unchanged lines" } else { "Show all lines" },
                CheckpointTextRequest { full: !request.full, page: 0, ..request },
                busy, cx,
            )).child(format!("{qualifier}+{added} −{removed}"));
        }
        let body = if text.body.is_empty() { "(Empty file)" } else { &text.body };
        panel = panel.child(views).child(super::reports::comparison_text(
            "ordinary.saved.checkpoints.text.content", &path, body, text.counts.is_some(), cx,
        ));
        if text.pages > 1 {
            let page = request.page;
            let last = text.pages - 1;
            let mut pager = div().flex().flex_wrap().items_center().gap_2()
                .child(format!("Page {} of {}", page + 1, text.pages));
            for (id, label, target) in [
                ("first", "First page", 0),
                ("prev", "Previous file page", page.saturating_sub(1)),
                ("next", "Next file page", (page + 1).min(last)),
                ("last", "Last page", last),
            ] {
                pager = pager.child(self.checkpoint_text_button(
                    id.into(), label, CheckpointTextRequest { page: target, ..request },
                    busy || page == target, cx,
                ));
            }
            panel = panel.child(pager);
        }
        let pane = self.checkpoints.live.clone();
        panel.child(Button::new("ordinary.saved.checkpoints.text.back")
            .label("Back to file selection")
            .on_activate(busy, cx.listener(move |this, _, _, cx| {
                if Arc::ptr_eq(&pane, &this.checkpoints.live) {
                    this.checkpoints.comparison = None;
                    cx.notify();
                }
            })))
    }
}
