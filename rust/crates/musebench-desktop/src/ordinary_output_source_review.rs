struct OutputLineReview {
    inventory: Arc<SavedRefreshResult>,
    location: output_locations::Location,
    text: Option<String>,
}

impl OrdinaryStartupView {
    fn output_location_controls(
        &self, mut area: Div, out: &OutputView, page: &Arc<SavedOutputPage>,
        disabled: bool, cx: &mut Context<Self>,
    ) -> Div {
        let files = self.navigation.refreshed_files.as_ref().filter(|f| f.owner == out.owner);
        let hits = output_locations::locations(
            &page.display_text, page.offset == 0,
            page.offset + page.units.len() == page.readable_length,
            |path| files.is_none_or(|f| f.browser.has_output_source(path)),
        );
        if hits.is_empty() {
            if files.is_some_and(|f| !f.browser.all_files)
                && !output_locations::locations(&page.display_text, page.offset == 0,
                    page.offset + page.units.len() == page.readable_length, |_| true).is_empty()
            {
                return area.child("Choose Show all files in the refreshed project to include unchanged source lines.");
            }
            return area;
        }
        let Some(files) = files else {
            return area.child("To review source lines, refresh project files first, then reopen saved output.");
        };
        area = area.child("Current reviewed source · The saved output may refer to an earlier revision.");
        for (i, location) in hits.into_iter().enumerate() {
            let inventory = files.result.clone();
            let expected = page.clone();
            area = area.child(
                Button::new(format!("ordinary.saved.outputs.source.{i}"))
                    .label(format!("Review {} · line {}", location.path, location.line))
                    .on_activate(disabled, cx.listener(move |v, _, w, cx| {
                        v.review_output_line(expected.clone(), inventory.clone(), location.clone(), w, cx)
                    })),
            );
        }
        if let Some(review) = out.line_review.as_ref().filter(|r| {
            Arc::ptr_eq(&r.inventory, &files.result) && files.browser.has_output_source(&r.location.path)
        }) {
            let loc = &review.location;
            area = area.child(format!("{} · line {} · revision {}", loc.path, loc.line,
                files.result.revision.chars().take(12).collect::<String>()));
            if let Some(text) = &review.text {
                area = area.child(reports::comparison_text_with_whitespace(
                    "ordinary.saved.outputs.source.line", &loc.path, text, false, false, cx,
                ));
            } else {
                area = area.child("This line is unavailable or the review changed. Refresh project files and reopen the output.");
            }
            area = area.child(Button::new("ordinary.saved.outputs.source.close")
                .label("Close source line")
                .on_activate(disabled, cx.listener(|v, _, _, cx| {
                    if let Some(out) = &mut v.navigation.setup.outputs {
                        out.line_review = None;
                        cx.notify();
                    }
                })));
        }
        area
    }

    fn review_output_line(
        &mut self, page: Arc<SavedOutputPage>, inventory: Arc<SavedRefreshResult>,
        location: output_locations::Location, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.busy() { return; }
        let Some(out) = self.navigation.setup.outputs.as_mut().filter(|out| {
            self.selected.as_ref() == Some(&out.owner)
                && self.saved.sidebar.active.as_ref() == Some(&out.owner)
                && out.page.as_ref().is_some_and(|p| Arc::ptr_eq(p, &page))
        }) else { return; };
        if !self.navigation.refreshed_files.as_ref().is_some_and(|f| {
            f.owner == out.owner && Arc::ptr_eq(&f.result, &inventory)
                && f.browser.has_output_source(&location.path)
        }) { return; }
        out.line_review = None;
        let source = out.source.clone();
        let expected = page.clone();
        let reviewed = inventory.clone();
        let target = location.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(35);
            let observed = source.read(&expected.id, expected.offset, "", deadline).ok()?;
            if observed.units != expected.units { return None; }
            let text = reviewed.reviewed_output_line(&target.path, target.line, deadline).ok()?;
            Some(if text.is_empty() {
                "(Empty line)".into()
            } else {
                let mut visible = String::new();
                for c in text.chars() {
                    if c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}'
                        | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
                    {
                        visible.extend(c.escape_default());
                    } else {
                        visible.push(c);
                    }
                }
                visible
            })
        });
        cx.spawn_in(w, async move |this, cx| {
            let text = job.await;
            let _ = this.update(cx, |v, cx| {
                v.loading = false;
                if let Some(out) = v.navigation.setup.outputs.as_mut().filter(|out| {
                    v.selected.as_ref() == Some(&out.owner)
                        && v.saved.sidebar.active.as_ref() == Some(&out.owner)
                        && out.page.as_ref().is_some_and(|p| Arc::ptr_eq(p, &page))
                        && v.navigation.refreshed_files.as_ref().is_some_and(|f| {
                            f.owner == out.owner && Arc::ptr_eq(&f.result, &inventory)
                                && f.browser.has_output_source(&location.path)
                        })
                }) {
                    out.line_review = Some(OutputLineReview { inventory, location, text });
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
