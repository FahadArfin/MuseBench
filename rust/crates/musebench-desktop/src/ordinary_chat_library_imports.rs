//! A separate cursor for immutable imported copies. Project filters, page
//! revisions and editing actions apply only to native chat rows.
use super::*;

impl OrdinaryStartupView {
    pub(super) fn search_imported_page(
        &mut self,
        query: String,
        previous: Option<(Arc<SavedImports>, bool)>,
        cx: &mut Context<Self>,
    ) {
        let request = self.chat_library.generation;
        let profile = self.saved.profile.clone();
        self.chat_library.imported = Some(ImportMatches {
            query: query.clone(),
            request,
            profile: profile.clone(),
            page: ImportPage::Pending,
        });
        // Don't block the project search on a large import archive. An empty
        // group can still have a continuation, even when the next hit is far away.
        let read = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(7);
            let page = match previous {
                Some((page, forward)) => page.page(forward, deadline),
                None => SavedImports::search(profile, &query, deadline),
            };
            page.ok()
                .filter(|result| result.query() == imports::trim(&query))
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                let Some(hits) = &mut view.chat_library.imported else {
                    return;
                };
                if hits.request != request
                    || !matches!(&hits.page, ImportPage::Pending)
                    || view.closing
                    || !Arc::ptr_eq(&hits.profile, &view.saved.profile)
                {
                    return;
                }
                hits.page = match result {
                    Some(page) => ImportPage::Ready(Arc::new(page)),
                    None => ImportPage::Unavailable,
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn import_results_current(
        &self,
        generation: u64,
        page: &Arc<SavedImports>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let library = &self.chat_library;
        self.section == Section::Code
            && !self.closing
            && !self.opening
            && !self.busy()
            && !self.navigation.writing
            && !self.has_full_view()
            && library.visible
            && !library.current_project
            && library.generation == generation
            && library.selected.is_none()
            && library.reading.is_none()
            && library.removal.is_none()
            && library.imported.as_ref().is_some_and(|hits| {
                Arc::ptr_eq(&hits.profile, &self.saved.profile)
                    && matches!(&hits.page, ImportPage::Ready(active) if Arc::ptr_eq(active, page))
                    && library.query.read(cx).value().as_ref() == hits.query.as_str()
            })
            && !library
                .query
                .update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
    }

    pub(super) fn render_import_matches(
        &self,
        mut panel: Div,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let library = &self.chat_library;
        let Some(hits) = &library.imported else {
            return panel;
        };
        if library.current_project || !Arc::ptr_eq(&hits.profile, &self.saved.profile) {
            return panel;
        }
        if library.query.read(cx).value().as_ref() != hits.query.as_str() {
            return panel.child("Press Enter to search the new text.");
        }
        let generation = library.generation;
        if matches!(&hits.page, ImportPage::Ready(page) if page.total() == 0) { return panel; }
        let heading = "Imported conversations · read-only";
        panel = panel.child(
            div()
                .id("ordinary.saved.imports.heading")
                .role(Role::Heading)
                .aria_label(heading)
                .child(heading),
        );
        let notice = match &hits.page {
            ImportPage::Pending => "Searching imported conversations…".into(),
            ImportPage::Unavailable => {
                "Could not verify the imported library. Search again to reload it.".into()
            }
            ImportPage::Ready(page) => imports::summary(page),
        };
        panel = panel.child(
            div()
                .id("ordinary.saved.imports.status")
                .role(Role::Status)
                .aria_label(notice.clone())
                .child(notice),
        );
        let ImportPage::Ready(page) = &hits.page else {
            return panel;
        };
        if page.has_previous() || page.has_next() {
            let mut pager = div().flex().flex_wrap().gap_2();
            for (id, label, forward, available) in [
                (
                    "ordinary.saved.imports.previous",
                    "Previous imports",
                    false,
                    page.has_previous(),
                ),
                (
                    "ordinary.saved.imports.next",
                    "Next imports",
                    true,
                    page.has_next(),
                ),
            ] {
                let page = page.clone();
                pager = pager.child(Button::new(id).label(label).on_activate(
                    busy || !available,
                    cx.listener(move |view, _, w, cx| {
                        if !available || !view.import_results_current(generation, &page, w, cx) {
                            return;
                        }
                        let query = view.chat_library.query.read(cx).value().to_string();
                        view.chat_library.reset_review();
                        view.search_imported_page(query, Some((page.clone(), forward)), cx);
                        cx.notify();
                    }),
                ));
            }
            panel = panel.child(pager);
        }
        if page.items().is_empty() {
            return panel;
        }
        let mut rows = div()
            .id("ordinary.saved.imports.results")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(180.))
            .overflow_y_scroll();
        for (index, card) in page.items().iter().enumerate() {
            let page = page.clone();
            let title = imports::plain(&card.title, 240);
            let title = if title.trim().is_empty() {
                "Untitled conversation".to_owned()
            } else {
                title
            };
            let origin = imports::source(card);
            let mut row = div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_1()
                .child(
                    Button::new(("ordinary.saved.imports.open", index))
                        .accessibility_label(format!(
                            "Read imported conversation · {title} · {origin}"
                        ))
                        .label(title)
                        .on_activate(
                            busy,
                            cx.listener(move |view, _, w, cx| {
                                if view.import_results_current(generation, &page, w, cx) {
                                    view.open_import_from_search(page.clone(), index, w, cx);
                                    if view.section == Section::Imports {
                                        view.chat_library.reset_review();
                                    }
                                }
                            }),
                        ),
                )
                .child(div().text_sm().child(origin));
            if let Some(snippet) = &card.snippet {
                row = row.child(div().text_sm().child(imports::plain(snippet, 266)));
            }
            rows = rows.child(row);
        }
        panel.child(rows)
    }
}
