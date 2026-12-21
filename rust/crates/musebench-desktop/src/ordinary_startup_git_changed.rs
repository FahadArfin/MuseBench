fn changed_request_current(
    request: &Arc<()>,
    current: &Arc<()>,
    paths: &Arc<Vec<String>>,
    displayed: Option<&Arc<Vec<String>>>,
) -> bool {
    Arc::ptr_eq(request, current) && displayed.is_some_and(|p| Arc::ptr_eq(p, paths))
}

fn changed_path_page<'a>(
    paths: &'a [String],
    query: &str,
    page: usize,
) -> (Vec<&'a String>, usize, usize) {
    let query = query.to_ascii_lowercase();
    let filtered: Vec<_> = paths
        .iter()
        .filter(|p| p.to_ascii_lowercase().contains(&query))
        .collect();
    let pages = (filtered.len().saturating_add(7) / 8).max(1);
    let page = page.min(pages - 1);
    (
        filtered.iter().skip(page * 8).take(8).copied().collect(),
        filtered.len(),
        page,
    )
}

fn changed_page_current(
    paths: &[String],
    query: &str,
    page: usize,
    rendered_query: &str,
    rendered_page: usize,
) -> bool {
    query == rendered_query && changed_path_page(paths, query, page).2 == rendered_page
}

fn changed_rendered_page_current(paths: &[String], query: &str, current_page: usize, rendered_page: usize) -> bool {
    changed_path_page(paths, query, current_page).2 == rendered_page
}

fn changed_path_summary(total: usize, count: usize, page: usize, pages: usize, selected: &str) -> String {
    let selection = if selected.is_empty() {
        "No comparison path selected".to_string()
    } else {
        let bounded: String = selected.chars().take(512).collect();
        format!("Selected comparison path: {bounded}")
    };
    format!("{total} changed paths · {count} matching · page {} of {pages}. {selection}. Filter paths above; select a path to review.", page + 1)
}

fn changed_path_label(path: &str, selected: &str) -> String {
    if path == selected {
        format!("Selected: {path}")
    } else {
        format!("Select: {path}")
    }
}

impl OrdinaryStartupView {
    fn git_changed_commit_controls(
        &self,
        compare: &GitCompare,
        fields: &CommitFields,
        picker: &WorktreePicker,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let disabled = disabled || self.busy();
        let mut panel = div().flex().flex_col().gap_1();
        let ids = fields.ids(cx);
        let selected = compare.choice.clone();
        let generation = picker.generation.clone();
        let token = compare.request.clone();
        panel = panel.child(
            Button::new("ordinary.git.changed.find")
                .label("Find changed paths between commits")
                .on_activate(
                    disabled || ids.is_none(),
                    cx.listener(move |view, _, window, cx| {
                        if view.busy()
                            || !view.current_checkout_page(&generation)
                            || !window.is_window_active()
                            || !window.is_visible()
                            || !view
                                .navigation
                                .worktrees
                                .iter()
                                .any(|r| Arc::ptr_eq(r, &selected))
                        {
                            return;
                        }
                        let Some(c) = view
                            .navigation
                            .worktree_picker
                            .as_mut()
                            .and_then(|p| p.comparison.as_mut())
                        else {
                            return;
                        };
                        if !Arc::ptr_eq(&c.choice, &selected) || !Arc::ptr_eq(&c.request, &token) {
                            return;
                        }
                        let Some(fields) = c.revisions.as_mut() else {
                            return;
                        };
                        if [&fields.base, &fields.tip].into_iter().any(|i| {
                            i.update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
                        }) {
                            return;
                        }
                        let Some((base, tip)) = fields.ids(cx) else {
                            return;
                        };
                        fields.changed = None;
                        fields.changed_page = 0;
                        c.result = None;
                        c.request = Arc::new(());
                        let request = c.request.clone();
                        let choice = selected.clone();
                        let generation = generation.clone();
                        let source = selected.clone();
                        let git_load = view.git_load.begin();
                        let task = cx.background_executor().spawn(async move {
                            source.discover_commit_changes(
                                &base,
                                &tip,
                                Instant::now() + Duration::from_secs(15),
                            )
                        });
                        cx.spawn_in(window, async move |view, cx| {
                            let result = task.await;
                            let _ = view.update(cx, |view, cx| {
                                if !view.git_load.finish(&git_load) { return; }
                                cx.notify();
                                if !view.current_checkout_page(&generation)
                                    || !view
                                        .navigation
                                        .worktrees
                                        .iter()
                                        .any(|r| Arc::ptr_eq(r, &choice))
                                {
                                    return;
                                }
                                let Some(c) = view
                                    .navigation
                                    .worktree_picker
                                    .as_mut()
                                    .and_then(|p| p.comparison.as_mut())
                                else {
                                    return;
                                };
                                if !Arc::ptr_eq(&c.choice, &choice)
                                    || !Arc::ptr_eq(&c.request, &request)
                                {
                                    return;
                                }
                                let Some(fields) = c.revisions.as_mut() else {
                                    return;
                                };
                                match result {
                                    Ok(paths) => fields.changed = Some(Arc::new(paths)),
                                    Err(_) => {
                                        view.status =
                                            "Changed paths could not be verified for these commits."
                                                .into()
                                    }
                                }
                            });
                        })
                        .detach();
                        cx.notify();
                    }),
                ),
        );
        if let Some(paths) = &fields.changed {
            let query = fields.changed_filter.read(cx).value().to_string();
            let filter = fields.changed_filter.clone();
            let generation = picker.generation.clone();
            let choice = compare.choice.clone();
            let token = compare.request.clone();
            let current = paths.clone();
            panel = panel.child(
                Input::new(&filter)
                    .aria_label("Filter changed commit paths")
                    .disabled(disabled),
            );
            let clear_filter = filter.clone();
            panel = panel.child(
                Button::new("ordinary.git.changed.clear-filter")
                    .label("Clear path filter")
                    .on_activate(
                        disabled || query.is_empty(),
                        cx.listener(move |view, _, window, cx| {
                            if view.busy()
                                || !view.current_checkout_page(&generation)
                                || !window.is_window_active()
                                || !window.is_visible()
                                || !view
                                    .navigation
                                    .worktrees
                                    .iter()
                                    .any(|r| Arc::ptr_eq(r, &choice))
                            {
                                return;
                            }
                            let Some(c) = view
                                .navigation
                                .worktree_picker
                                .as_ref()
                                .and_then(|p| p.comparison.as_ref())
                            else {
                                return;
                            };
                            let Some(f) = c.revisions.as_ref() else {
                                return;
                            };
                            if !Arc::ptr_eq(&c.choice, &choice)
                                || !changed_request_current(
                                    &token,
                                    &c.request,
                                    &current,
                                    f.changed.as_ref(),
                                )
                                || f.changed_filter.entity_id() != clear_filter.entity_id()
                                || clear_filter
                                    .update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
                            {
                                return;
                            }
                            clear_filter.update(cx, |i, cx| i.set_value(String::new(), window, cx));
                            cx.notify();
                        }),
                    ),
            );
            let (filtered, count, page) = changed_path_page(paths, &query, fields.changed_page);
            let pages = (count.saturating_add(7) / 8).max(1);
            let selected_path = compare.path.read(cx).value().to_string();
            let summary = changed_path_summary(paths.len(), count, page, pages, &selected_path);
            panel = panel.child(div().id("ordinary.saved.git.changed.summary").role(Role::Status).aria_label(summary.clone()).child(summary));
            for (name, label, target, blocked) in [
                (
                    "previous",
                    "Previous paths",
                    page.saturating_sub(1),
                    page == 0,
                ),
                ("next", "Next paths", page + 1, page + 1 >= pages),
            ] {
                let token = compare.request.clone();
                let current = paths.clone();
                let generation = picker.generation.clone();
                let choice = compare.choice.clone();
                let filter = fields.changed_filter.clone();
                let expected_query = query.clone();
                panel = panel.child(
                    Button::new(format!("ordinary.git.changed.{name}"))
                        .label(label)
                        .on_activate(
                            disabled || blocked,
                            cx.listener(move |view, _, window, cx| {
                                if view.busy()
                                    || !view.current_checkout_page(&generation)
                                    || !window.is_window_active()
                                    || !window.is_visible()
                                    || !view
                                        .navigation
                                        .worktrees
                                        .iter()
                                        .any(|r| Arc::ptr_eq(r, &choice))
                                {
                                    return;
                                }
                                let Some(c) = view
                                    .navigation
                                    .worktree_picker
                                    .as_mut()
                                    .and_then(|p| p.comparison.as_mut())
                                else {
                                    return;
                                };
                                if !Arc::ptr_eq(&c.choice, &choice)
                                    || !Arc::ptr_eq(&c.request, &token)
                                {
                                    return;
                                }
                                let Some(f) = c.revisions.as_mut() else {
                                    return;
                                };
                                if f.changed_filter.entity_id() == filter.entity_id()
                                    && changed_page_current(
                                        &current,
                                        filter.read(cx).value().as_ref(),
                                        f.changed_page,
                                        &expected_query,
                                        page,
                                    )
                                    && f.changed.as_ref().is_some_and(|p| Arc::ptr_eq(p, &current))
                                    && changed_rendered_page_current(&current, &expected_query, f.changed_page, page)
                                {
                                    f.changed_page = target;
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
            for (index, path) in filtered.iter().enumerate() {
                let path = (*path).clone();
                let token = compare.request.clone();
                let current = paths.clone();
                let generation = picker.generation.clone();
                let choice = compare.choice.clone();
                let filter = fields.changed_filter.clone();
                let expected_query = query.clone();
                panel = panel.child(
                    Button::new(format!("ordinary.git.changed.select.{page}.{index}"))
                        .label(changed_path_label(&path, &selected_path))
                        .on_activate(
                            disabled,
                            cx.listener(move |view, _, window, cx| {
                                if view.busy()
                                    || !view.current_checkout_page(&generation)
                                    || !window.is_window_active()
                                    || !window.is_visible()
                                    || !view
                                        .navigation
                                        .worktrees
                                        .iter()
                                        .any(|r| Arc::ptr_eq(r, &choice))
                                {
                                    return;
                                }
                                let Some(c) = view
                                    .navigation
                                    .worktree_picker
                                    .as_mut()
                                    .and_then(|p| p.comparison.as_mut())
                                else {
                                    return;
                                };
                                if !Arc::ptr_eq(&c.choice, &choice)
                                    || !changed_request_current(
                                        &token,
                                        &c.request,
                                        &current,
                                        c.revisions.as_ref().and_then(|f| f.changed.as_ref()),
                                    )
                                    || !c.revisions.as_ref().is_some_and(|f| {
                                        f.changed_filter.entity_id() == filter.entity_id()
                                            && changed_page_current(
                                                &current,
                                                filter.read(cx).value().as_ref(),
                                                f.changed_page,
                                                &expected_query,
                                                page,
                                            )
                                            && changed_rendered_page_current(&current, &expected_query, f.changed_page, page)
                                    })
                                    || c.path.update(cx, |i, cx| {
                                        i.marked_text_range(window, cx).is_some()
                                    })
                                {
                                    return;
                                }
                                c.path
                                    .update(cx, |i, cx| i.set_value(path.clone(), window, cx));
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        panel
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn changed_paths_filter_and_page_are_bounded() {
    let paths: Vec<String> = (0..19).map(|n| format!("Src/file{n:02}.rs")).collect();
    let (first, count, page) = changed_path_page(&paths, "src/FILE", 0);
    assert_eq!((first.len(), count, page), (8, 19, 0));
    let (last, count, page) = changed_path_page(&paths, "", usize::MAX);
    assert_eq!((last.len(), count, page), (3, 19, 2));
    assert_eq!(last[0], "Src/file16.rs");
    let (none, count, page) = changed_path_page(&paths, "missing", 9);
    assert!(none.is_empty());
    assert_eq!((count, page), (0, 0));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn changed_path_label_reflects_current_selection() {
    assert_eq!(changed_path_label("src/a.rs", "src/a.rs"), "Selected: src/a.rs");
    assert_eq!(changed_path_label("src/a.rs", "src/b.rs"), "Select: src/a.rs");
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn changed_request_rejects_replaced_token_or_list() {
    let token = Arc::new(());
    let paths = Arc::new(vec!["a".to_string()]);
    assert!(changed_request_current(
        &token,
        &token,
        &paths,
        Some(&paths)
    ));
    assert!(!changed_request_current(
        &token,
        &Arc::new(()),
        &paths,
        Some(&paths)
    ));
    assert!(!changed_request_current(
        &token,
        &token,
        &paths,
        Some(&Arc::new(vec!["a".to_string()]))
    ));
    assert!(!changed_request_current(&token, &token, &paths, None));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn changed_path_filter_is_independent_of_selected_path() {
    let paths = vec![
        "src/a.rs".to_string(),
        "src/b.rs".to_string(),
        "docs/a.md".to_string(),
    ];
    let (before, count, _) = changed_path_page(&paths, "src/", 0);
    let selected = before[0].clone();
    let (after, after_count, _) = changed_path_page(&paths, "src/", 0);
    assert_eq!(selected, "src/a.rs");
    assert_eq!(count, 2);
    assert_eq!(after_count, 2);
    assert_eq!(before, after);
    assert_eq!(changed_path_page(&paths, "", 0).1, 3);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn changed_page_rejects_callbacks_from_a_previous_page() {
    let paths: Vec<String> = (0..19).map(|n| format!("src/file{n:02}.rs")).collect();
    assert!(changed_page_current(&paths, "src/", 0, "src/", 0));
    assert!(!changed_page_current(&paths, "src/", 1, "src/", 0));
    assert!(!changed_page_current(&paths, "file01", 0, "src/", 0));
    assert!(changed_page_current(&paths, "src/", usize::MAX, "src/", 2));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn changed_callbacks_reject_another_rendered_page() {
    let paths: Vec<String> = (0..19).map(|n| format!("src/{n}.rs")).collect();
    assert!(changed_rendered_page_current(&paths, "src/", 1, 1));
    assert!(!changed_rendered_page_current(&paths, "src/", 2, 1));
    assert!(!changed_rendered_page_current(&paths, "src/", 0, 1));
    assert!(changed_rendered_page_current(&paths, "src/", usize::MAX, 2));
    assert!(changed_rendered_page_current(&paths, "src/18.rs", 2, 0));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn changed_path_status_announces_selection_without_filtering() {
    let status = changed_path_summary(19, 3, 0, 1, "src/é.rs");
    assert!(status.contains("3 matching"));
    assert!(status.contains("Selected comparison path: src/é.rs"));
    assert!(changed_path_summary(19, 3, 0, 1, "").contains("No comparison path selected"));
}
