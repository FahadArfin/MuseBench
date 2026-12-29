use gpui_kit::prelude::FluentBuilder as _;

// Microsoft’s unmodified blue stable icon, from the VS Code brand kit.
// https://code.visualstudio.com/brand#icon
fn vs_code_mark(disabled: bool) -> impl IntoElement {
    static MARK: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    let icon = MARK.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../assets/vscode.svg").to_vec(),
        ))
    });
    img(icon.clone())
        .size(px(18.))
        .opacity(if disabled { 0.42 } else { 1. })
}

const MARKED_REVIEWED: &str = "File marked reviewed.";

pub(super) fn delta_label(added: u64, removed: u64, approximate: bool, cx: &App) -> Div {
    let dark = cx.theme().is_dark();
    let counts = div()
        .flex_none()
        .flex()
        .gap_1()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM);
    let counts = if approximate {
        counts.child("≈")
    } else {
        counts
    };
    counts
        .child(
            div()
                .text_color(rgb(if dark { 0x63ddb2 } else { 0x006341 }))
                .child(format!("+{added}")),
        )
        .child(
            div()
                .text_color(rgb(if dark { 0xff928d } else { 0xb4232b }))
                .child(format!("−{removed}")),
        )
}

const QUICK_FILES: usize = 12;

#[derive(Clone)]
pub(super) struct ReviewEditor {
    profile: Arc<OrdinaryProfile>,
    generation: String,
    project: String,
    task: String,
    folder: String,
    request: Request,
    key: ChangeKey,
    version: u64,
}

impl ReviewEditor {
    pub(super) fn prepare(&self) -> Option<musebench_platform::ordinary_profile::PreparedCodeFile> {
        musebench_platform::ordinary_profile::SavedProjectLauncher::prepare_code_file(
            self.profile.clone(),
            &self.project,
            &self.task,
            &self.folder,
            &self.request,
            Instant::now() + Duration::from_secs(6),
        )
        .ok()
    }

    pub(super) fn current(&self, v: &OrdinaryStartupView) -> bool {
        v.quick_editor_target().is_some_and(|other| {
            self.key == other.key
                && self.version == other.version
                && self.request == other.request
                && self.task == other.task
                && self.project == other.project
                && self.folder == other.folder
                && self.generation == other.generation
                && Arc::ptr_eq(&self.profile, &other.profile)
        })
    }
}

fn review_rows<'a>(
    order: &'a [usize],
    hidden: Option<&'a BTreeSet<usize>>,
) -> impl DoubleEndedIterator<Item = usize> + 'a {
    order
        .iter()
        .copied()
        .filter(move |i| hidden.is_none_or(|marks| !marks.contains(i)))
}

// The optional continuation is independent of the F7 order. Follow the
// visible sequence, then offer the closest skipped file before the anchor.
fn outstanding_file(order: &[usize], current: usize, reviewed: &BTreeSet<usize>) -> Option<usize> {
    let at = order.iter().position(|&index| index == current)?;
    review_rows(&order[at + 1..], Some(reviewed))
        .next()
        .or_else(|| review_rows(&order[..at], Some(reviewed)).next_back())
}

// Locate the current file before filtering. Marking it reviewed should keep
// the diff on screen, with its neighbors and list page still well defined.
fn review_position(
    order: &[usize],
    i: usize,
    hidden: Option<&BTreeSet<usize>>,
) -> Option<(usize, Option<usize>, Option<usize>)> {
    let at = order.iter().position(|&n| n == i)?;
    let before = &order[..at];
    Some((
        if hidden.is_some() {
            review_rows(before, hidden).count()
        } else {
            at
        },
        review_rows(before, hidden).next_back(),
        review_rows(&order[at + 1..], hidden).next(),
    ))
}

impl ChangeBrowser {
    fn quick_position(
        &self,
        i: usize,
        remaining: bool,
    ) -> Option<(usize, Option<usize>, Option<usize>)> {
        review_position(&self.matched, i, remaining.then_some(&self.reviewed))
    }

    fn quick_count(&self, remaining: bool) -> usize {
        self.matched.len() - if remaining { self.totals.reviewed } else { 0 }
    }
}

impl OrdinaryStartupView {
    pub(super) fn quick_editor_target(&self) -> Option<ReviewEditor> {
        let r = &self.reports;
        if self.section != Section::Code
            || !self.summary_diff_visible()
            || r.quick_files.is_some()
            || self.chat_tools_expanded
            || self.chat_find_open()
            || self.closing
            || self.opening
            || self.has_full_view()
            || self.busy()
            || self.navigation.writing
        {
            return None;
        }
        let b = r.browser.as_ref()?;
        let request @ Request::File {
            path,
            run,
            revision,
            ..
        } = r.request.as_ref()?
        else {
            return None;
        };
        let Page::File {
            item,
            after_hash: Some(_),
            ..
        } = r.page.as_ref()?
        else {
            return None;
        };
        if !b.key.capture
            || r.owner.as_ref() != Some(&b.owner)
            || b.capture
                .as_ref()
                .is_none_or(|(id, rev)| id != run || rev != revision)
            || b.index.files.get(b.selected?)?.path != *path
            || item.path != *path
            || item.binary
            || item.status == "deleted"
            || item.review_block.is_some()
        {
            return None;
        }
        Some(ReviewEditor {
            profile: self.saved.profile.clone(),
            generation: self.saved.generation.clone(),
            project: b.owner.project_id.clone(),
            task: b.owner.task_id.clone()?,
            folder: self.saved.sidebar.active_project_root.clone()?,
            request: request.clone(),
            key: b.key,
            version: b.version,
        })
    }

    fn open_quick_editor(
        &mut self,
        key: ChangeKey,
        version: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reports.editor_ticket.is_some()
            || self.private_workspace_visible(cx)
            || !super::shortcuts::foreground_workspace_focus(w)
        {
            return;
        }
        let Some(target) = self
            .quick_editor_target()
            .filter(|t| t.key == key && t.version == version)
        else {
            return;
        };
        let ticket = Arc::new(());
        self.reports.editor_ticket = Some(ticket.clone());
        let job = cx.background_executor().spawn(async move {
            let result = target.prepare();
            (target, result)
        });
        cx.spawn_in(w, async move |view, cx| {
            let (target, result) = job.await;
            let _ = view.update_in(cx, |v, w, cx| {
                if !report_read_current(v.reports.editor_ticket.as_ref(), &ticket) {
                    return;
                }
                v.reports.editor_ticket = None;
                cx.notify();
                if !target.current(v) || v.private_workspace_visible(cx) {
                    return;
                }
                let Some(file) = result else {
                    v.reports.notice = "Couldn’t verify the working file. Reopen the diff.".into();
                    return;
                };
                if !file.editor_available() {
                    v.reports.notice =
                        "VS Code wasn’t found in the standard install folders.".into();
                } else if !file.launch(|| super::shortcuts::foreground_workspace_focus(w)) {
                    v.reports.notice =
                        "Couldn’t open VS Code. Keep MuseBench in front and try again.".into();
                } else {
                    v.reports.notice.clear();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn escape_quick_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.reports.page, Some(Page::File { .. })) {
            if self.reports.quick_more {
                self.reports.quick_more = false;
                self.keyboard.review_tools.focus(w, cx);
                cx.notify();
                return;
            }
            if self.reports.quick_files.take().is_some() {
                self.keyboard.review_files.focus(w, cx);
                cx.notify();
                return;
            }
        }
        self.close_quick_review(cx);
        if self.keyboard.history.contains_focused(w, cx) || w.focused(cx).is_none() {
            self.keyboard.history.focus(w, cx);
        }
    }

    pub(super) fn close_quick_review(&mut self, cx: &mut Context<Self>) {
        // Dismissing the viewer should not throw away an unfinished line comment.
        if self.reports.run_note.is_none() {
            self.reports = ReportPanel::default();
        }
        self.reports.from_summary = false;
        self.reports.editor_ticket = None;
        self.reports.quick_files = None;
        self.reports.quick_more = false;
        cx.notify();
    }

    pub(super) fn step_quick_review(
        &mut self,
        previous: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let r = &self.reports;
        if r.quick_more || r.quick_files.is_some() || !matches!(r.page, Some(Page::File { .. })) {
            return false;
        }
        let Some(b) = r.browser.as_ref() else {
            return false;
        };
        let Some((_, prev, next)) = b
            .selected
            .and_then(|i| b.quick_position(i, r.quick_remaining))
        else {
            return false;
        };
        let Some(target) = (if previous { prev } else { next }) else {
            return false;
        };
        self.change_action(b.key, ChangeAction::Open(target), w, cx);
        true
    }

    fn quick_files_button(
        &self,
        page: Option<usize>,
        label: &'static str,
        icon: ShellIcon,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let key = self.reports.browser.as_ref().map(|b| b.key);
        Button::new(label)
            .ghost()
            .compact()
            .rounded_full()
            .icon(icon)
            .accessibility_label(label)
            .tooltip(label)
            .on_activate(
                disabled,
                cx.listener(move |v, _, _, cx| {
                    v.show_review_files(key, page, cx);
                }),
            )
    }

    fn show_review_files(
        &mut self,
        key: Option<ChangeKey>,
        page: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.summary_diff_visible() && self.reports.browser.as_ref().map(|b| b.key) == key {
            self.reports.quick_files = page;
            self.reports.editor_ticket = None;
            self.reports.quick_more = false;
            cx.notify();
        }
    }

    fn set_remaining_filter(&mut self, key: ChangeKey, remaining: bool, cx: &mut Context<Self>) {
        if self.summary_diff_visible() && self.reports.browser.as_ref().map(|b| b.key) == Some(key)
        {
            self.reports.quick_files = Some(0);
            self.reports.quick_remaining = remaining;
            cx.notify();
        }
    }

    fn browse_quick_files(&mut self, key: ChangeKey, version: u64, cx: &mut Context<Self>) {
        let Some(b) = self
            .reports
            .browser
            .as_ref()
            .filter(|b| b.key == key && b.version == version)
        else {
            return;
        };
        let remaining = self.reports.quick_remaining;
        let Some((at, _, _)) = b.selected.and_then(|i| b.quick_position(i, remaining)) else {
            return;
        };
        let page = at.min(b.quick_count(remaining).saturating_sub(1)) / QUICK_FILES;
        self.show_review_files(Some(key), Some(page), cx);
    }

    fn quick_file_list(
        &self,
        b: &ChangeBrowser,
        page: usize,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let remaining = self.reports.quick_remaining;
        let total = b.quick_count(remaining);
        let rows_in_order = review_rows(&b.matched, remaining.then_some(&b.reviewed));
        let page = page.min(total.saturating_sub(1) / QUICK_FILES);
        let start = page * QUICK_FILES;
        let end = (start + QUICK_FILES).min(total);
        let muted = cx.theme().muted_foreground;
        let mut panel = div().min_h_0().flex_1().flex().flex_col();
        let mut rows = div()
            .id("review.file-list")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .p_2();
        if total == 0 {
            return panel.child(div().py_4().text_color(muted).child(
                if self.reports.quick_remaining {
                    "All files reviewed"
                } else {
                    "No changes to show"
                },
            ));
        }
        for i in rows_in_order.skip(start).take(end - start) {
            let file = &b.index.files[i];
            let name = file.path.clone();
            let reviewed = b.reviewed.contains(&i);
            let mut row = div()
                .flex()
                .items_center()
                .w_full()
                .min_w_0()
                .gap_2()
                .text_size(px(13.));
            row = if reviewed {
                row.child(
                    gpui_kit::component::Icon::new(ShellIcon::CircleCheck)
                        .size(px(15.))
                        .text_color(cx.theme().primary)
                        .flex_none(),
                )
            } else {
                row.child(
                    gpui_kit::component::Icon::new(ShellIcon::FileDiff)
                        .size(px(15.))
                        .text_color(muted)
                        .flex_none(),
                )
            };
            row = row.child(div().min_w_0().flex_1().truncate().child(name.clone()));
            if file.binary || file.status != "modified" {
                let tag = if file.binary {
                    "Binary"
                } else if file.status == "added" {
                    "Added"
                } else {
                    "Deleted"
                };
                row = row.child(div().text_color(muted).text_xs().child(tag));
            }
            if let Some((add, remove)) = file.counts {
                row = row.child(delta_label(add, remove, file.approximate, cx));
            }
            let key = b.key;
            let version = b.version;
            let status = if reviewed { "Reviewed" } else { &file.status };
            rows = rows.child(
                Button::new(("review.row", i))
                    .ghost()
                    .w_full()
                    .rounded_lg()
                    .justify_start()
                    .tooltip(format!("{name} · {status}"))
                    .accessibility_label(format!("Open {name} · {status}"))
                    .child(row)
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, w, cx| {
                            if v.summary_diff_visible()
                                && v.current_changes_mut(key)
                                    .is_some_and(|cur| cur.version == version)
                            {
                                v.change_action(key, ChangeAction::Open(i), w, cx);
                            }
                        }),
                    ),
            );
        }
        panel = panel.child(rows);
        if total > QUICK_FILES {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_color(muted)
                    .text_xs()
                    .py_2()
                    .child(self.quick_files_button(
                        Some(page.saturating_sub(1)),
                        "Previous files",
                        ShellIcon::ChevronLeft,
                        busy || page == 0,
                        cx,
                    ))
                    .child(format!("{}–{end} of {total}", start + 1))
                    .child(self.quick_files_button(
                        Some(page + 1),
                        "Next files",
                        ShellIcon::ChevronRight,
                        busy || end == total,
                        cx,
                    )),
            );
        }
        panel
    }

    pub(super) fn quick_review_panel(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.chat_selection_busy() || self.closing;
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let close_owner = self.report_owner();
        let back = Button::new("review.back")
            .ghost()
            .compact()
            .rounded_full()
            .icon(ShellIcon::ArrowLeft)
            .tooltip(
                if self.reports.quick_more
                    || (self.reports.quick_files.is_some()
                        && matches!(self.reports.page, Some(Page::File { .. })))
                {
                    "Back to chat"
                } else {
                    "Back to chat · Esc"
                },
            )
            .accessibility_label("Back to chat")
            .on_activate(
                busy,
                cx.listener(move |v, _, w, cx| {
                    if v.report_owner() == close_owner {
                        v.close_quick_review(cx);
                        v.keyboard.history.focus(w, cx);
                    }
                }),
            );
        let mut top = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .flex_none()
            .py_2()
            .px_2()
            .child(back);
        let mut panel = div()
            .id("quick-review")
            .track_focus(&crate::accessibility::tab_target(
                &self.keyboard.history,
                true,
            ))
            .focus_visible(|style| style.border_color(cx.theme().ring))
            .role(Role::Group)
            .aria_label("Review changes")
            .min_h_0()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .mb_3()
            .flex()
            .flex_col()
            .border_1()
            .border_color(border)
            .rounded(px(16.))
            .text_size(px(13.));
        let r = &self.reports;
        let listing = r.listing.as_ref().or(r.page.as_ref());
        if let Some(Page::Files {
            scope_note: Some(note),
            ..
        }) = listing
        {
            panel = panel.child(
                div()
                    .id("quick.scope")
                    .role(Role::Status)
                    .px_3()
                    .pt_2()
                    .text_xs()
                    .text_color(muted)
                    .child(*note),
            );
        }
        let selected = match (r.request.as_ref(), r.page.as_ref(), r.browser.as_ref()) {
            (
                Some(request @ Request::File { path, .. }),
                Some(Page::File { item, content, .. }),
                Some(b),
            ) if r.quick_files.is_none() && item.path == *path => b
                .selected
                .filter(|&i| b.index.files.get(i).is_some_and(|f| f.path == *path))
                .map(|i| (request, b, i, item, content)),
            _ => None,
        };
        let Some((
            request @ Request::File {
                run,
                revision,
                path,
                view,
                page,
            },
            b,
            i,
            item,
            content,
        )) = selected
        else {
            top = top
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Changes"))
                .child(div().flex_1());
            let page = r.quick_files.unwrap_or(0);
            if let (Some(b), Some(_)) = (&r.browser, &r.page) {
                if b.totals.unknown == 0 && (b.totals.added > 0 || b.totals.removed > 0) {
                    if let (Ok(added), Ok(removed)) =
                        (b.totals.added.try_into(), b.totals.removed.try_into())
                    {
                        top = top.child(delta_label(added, removed, b.totals.estimated, cx));
                    }
                }
                if !b.reviewed.is_empty() || r.quick_remaining {
                    let key = b.key;
                    let remaining = r.quick_remaining;
                    let label = if remaining {
                        format!("Show all {}", b.index.files.len())
                    } else {
                        format!("{} of {} reviewed", b.reviewed.len(), b.index.files.len())
                    };
                    let hint = if remaining {
                        "Show all files"
                    } else {
                        "Show unreviewed files"
                    };
                    top = top.child(
                        Button::new("quick.remaining")
                            .icon(ShellIcon::ListFilter)
                            .label(label)
                            .compact()
                            .rounded_full()
                            .selected(remaining)
                            .accessibility_label(hint)
                            .tooltip(hint)
                            .on_activate(
                                busy,
                                cx.listener(move |v, _, _, cx| {
                                    v.set_remaining_filter(key, !remaining, cx);
                                }),
                            ),
                    );
                }
                return div().flex().flex_1().min_h_0().min_w_0().flex_col().child(
                    panel
                        .child(top.border_b_1().border_color(border))
                        .child(self.quick_file_list(b, page, busy, cx)),
                );
            }
            panel = panel.child(top);
            if r.read_ticket.is_some() {
                panel = panel.child(div().mx_3().h(px(3.)).rounded_full().bg(border));
            } else {
                let reason = match &r.page {
                    Some(Page::Files { status, .. }) if !status.is_empty() => status.as_str(),
                    _ => "This change could not be verified. Reopen the run to try again.",
                };
                panel = panel.child(div().p_3().text_color(muted).child(reason.to_owned()));
            }
            return div().min_h_0().flex_1().flex().child(panel);
        };
        let at = b.quick_position(i, r.quick_remaining);
        let filename = path.rsplit('/').next().unwrap_or(path);
        top = top.child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(filename.to_owned()),
        );
        if let Some((a, d)) = item.counts.or(b.index.files[i].counts) {
            top = top.child(delta_label(
                a,
                d,
                item.approximate || b.index.files[i].approximate,
                cx,
            ));
        }
        // Verification belongs in the existing mark slot. A temporary notice
        // row here would shift every line while the user is reading the diff.
        let checking = self.loading && r.notice == CHECKING_REVIEW && item.review_token.is_some();
        if checking {
            top = top.child(
                div()
                    .id("review.verifying")
                    .role(Role::Status)
                    .aria_label(CHECKING_REVIEW)
                    .w(px(104.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_color(muted)
                    .child(interaction_motion::working(self.motion.animate_activity, cx))
                    .child("Checking"),
            );
        } else if item.review_token.is_some() {
            let checked = b.reviewed.contains(&i);
            let mark = if checked { "Reviewed" } else { "Mark reviewed" };
            let mark_button = change_button(
                b,
                "quick.mark",
                mark.into(),
                ChangeAction::Review(i),
                busy || self.busy(),
                cx,
            )
            .compact()
            .rounded_full()
            .w(px(104.))
            .selected(checked)
            .when(checked, |button| button.icon(ShellIcon::CircleCheck))
            .tooltip(if checked {
                "Remove review mark"
            } else {
                "Mark file as reviewed"
            });
            top = top.child(interaction_motion::confirm(
                mark_button,
                checked && r.notice == MARKED_REVIEWED,
                cx,
            ));
        }
        let key = b.key;
        let version = b.version;
        let opening_editor = r.editor_ticket.is_some();
        let editor_label = if item.status == "deleted" {
            "Deleted files have no working copy"
        } else if item.binary {
            "Open in VS Code is available for text files"
        } else if item.review_block.is_some() {
            "Recheck the working file before opening it"
        } else if opening_editor {
            "Checking working file…"
        } else {
            "Open in VS Code"
        };
        let editor_disabled = busy || opening_editor || self.quick_editor_target().is_none();
        top = top.child(
            Button::new("review.open-editor")
                .ghost()
                .compact()
                .rounded_full()
                .size_8()
                .p_0()
                .when(opening_editor, |button| button.icon(ShellIcon::Clock))
                .when(!opening_editor, |button| {
                    button.child(vs_code_mark(editor_disabled))
                })
                .accessibility_label(editor_label)
                .tooltip(editor_label)
                .on_activate(
                    editor_disabled,
                    cx.listener(move |v, _, w, cx| v.open_quick_editor(key, version, w, cx)),
                ),
        );
        top = top.child(
            Button::new("review.options")
                .track_focus(&self.keyboard.review_tools)
                .ghost()
                .compact()
                .rounded_full()
                .icon(ShellIcon::Ellipsis)
                .accessibility_label("Review tools")
                .tooltip("Review tools")
                .selected(r.quick_more)
                .on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        if v.current_changes_mut(key)
                            .is_some_and(|cur| cur.version == version)
                        {
                            v.reports.quick_more = !v.reports.quick_more;
                            cx.notify();
                        }
                    }),
                ),
        );
        let mut modes = div()
            .flex()
            .gap_1()
            .items_center()
            .px_2()
            .pb_2()
            .flex_wrap()
            .flex_none();
        let tab_index = |mode| match mode {
            View::Changes => 0,
            View::Before => 1,
            View::After => 2,
        };
        let mut tabs = div()
            .relative()
            .flex()
            .flex_none()
            .h_8()
            .items_center()
            .child(interaction_motion::review_tab(tab_index(*view), cx));
        for (mode, title) in [
            (View::Changes, "Diff"),
            (View::Before, "Before"),
            (View::After, "After"),
        ] {
            // The active tab remains legible in either theme. Selecting it
            // again should not reload the file or reset its scroll offset.
            let id = SharedString::from(format!("quick.{title}"));
            let tab = if mode == *view {
                Button::new(id)
                    .ghost()
                    .label(title)
                    .selected(true)
                    .bg(transparent_black())
                    .text_color(cx.theme().foreground)
            } else {
                self.report_action(
                    format!("quick.{title}"),
                    title.into(),
                    version_request(run, revision, path, mode, 0),
                    busy,
                    cx,
                )
                .ghost()
                .text_color(muted)
            };
            tabs = tabs.child(
                tab.compact()
                    .rounded_lg()
                    .h_8()
                    .w(px(interaction_motion::TAB_WIDTH))
                    .p_0()
                    .flex_none(),
            );
        }
        modes = modes.child(tabs).child(div().flex_1());
        if let Some((position, prev, next)) = at {
            let total = b.quick_count(r.quick_remaining);
            let fraction = if r.quick_remaining && b.reviewed.contains(&i) {
                format!("{total} left")
            } else {
                format!("{} / {total}", position + 1)
            };
            let browse = if r.quick_remaining {
                "Browse unreviewed files"
            } else {
                "Browse changed files"
            };
            let step = |target: Option<usize>,
                        id: &'static str,
                        title: &'static str,
                        icon: ShellIcon,
                        cx: &mut Context<Self>| {
                change_button(
                    b,
                    id,
                    String::new(),
                    ChangeAction::Open(target.unwrap_or(i)),
                    busy || target.is_none(),
                    cx,
                )
                .compact()
                .ghost()
                .rounded_full()
                .icon(icon)
                .accessibility_label(title)
                .tooltip(if id == "quick.prev" {
                    "Previous file · Shift+F7"
                } else {
                    "Next file · F7"
                })
            };
            modes = modes
                .child(step(
                    prev,
                    "quick.prev",
                    "Previous file",
                    ShellIcon::ChevronLeft,
                    cx,
                ))
                .child(
                    Button::new("quick.all")
                        .track_focus(&self.keyboard.review_files)
                        .icon(if r.quick_remaining {
                            ShellIcon::ListFilter
                        } else {
                            ShellIcon::List
                        })
                        .label(fraction)
                        .compact()
                        .rounded_lg()
                        .ghost()
                        .tooltip(browse)
                        .accessibility_label(browse)
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, _, cx| {
                                v.browse_quick_files(key, version, cx);
                            }),
                        ),
                )
                .child(step(
                    next,
                    "quick.next",
                    "Next file",
                    ShellIcon::ChevronRight,
                    cx,
                ));
        }
        panel = panel
            .child(top)
            .child(modes.border_b_1().border_color(border));
        if let Some(reason) = item.review_block {
            panel = panel.child(
                div()
                    .id("quick.stale")
                    .role(Role::Status)
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .text_color(muted)
                    .child(div().flex_1().min_w_0().child(reason))
                    .child(
                        self.report_action(
                            "quick.recheck".into(),
                            "Check again".into(),
                            request.clone(),
                            busy,
                            cx,
                        )
                        .ghost()
                        .compact()
                        .rounded_full()
                        .accessibility_label("Recheck the current file"),
                    ),
            );
        } else if !checking && !r.notice.is_empty()
            && !matches!(
                r.notice.as_str(),
                MARKED_REVIEWED | "Review mark removed."
            )
        {
            panel = panel.child(
                div()
                    .id("review.notice")
                    .role(Role::Status)
                    .px_3()
                    .py_1()
                    .text_color(muted)
                    .child(r.notice.clone()),
            );
        }
        let (body, pages) = match content {
            Content::TextPage { text, pages } if !text.is_empty() => (text.as_str(), *pages),
            Content::Message(s) => (s.as_str(), 1),
            _ => ("Empty file", 1),
        };
        if r.quick_more {
            let more = div()
                .id("quick.more")
                .max_h(relative(0.45))
                .overflow_y_scroll()
                .p_3()
                .border_b_1()
                .border_color(border)
                .child(self.change_file_actions(
                    b,
                    i,
                    if matches!(content, Content::TextPage { .. }) {
                        body
                    } else {
                        ""
                    },
                    *view,
                    pages,
                    busy,
                    cx,
                ))
                .when(item.review_block.is_none() && !item.binary, |panel| {
                    if *view == View::Changes && item.review_token.is_some() {
                        panel.child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .px_2()
                                .pt_1()
                                .child("Comment on a line in Before or After."),
                        )
                    } else {
                        panel.child(self.run_feedback_controls(b, i, item, *view, busy, cx))
                    }
                });
            panel = panel.child(more);
        }
        let display = comparison_text_with_whitespace(
            "quick.diff",
            path,
            body,
            *view == View::Changes,
            b.show_whitespace && b.diff_rows.is_some(),
            cx,
        )
        .text_size(px(13.))
        .line_height(px(20.))
        .min_h_0()
        .flex_1()
        .max_h(relative(1.));
        panel = panel.child(b.track_diff_scroll(display));
        let mut footer = div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(40.))
            .border_t_1()
            .border_color(border)
            .text_color(muted)
            .text_xs()
            .gap_1()
            .px_3()
            .child(div().flex_1().min_w_0().truncate().child(path.clone()));
        if pages > 1 {
            let turn = |n,
                        id: &'static str,
                        icon: ShellIcon,
                        title: &'static str,
                        disabled,
                        cx: &mut Context<Self>| {
                self.report_action(
                    id.into(),
                    String::new(),
                    paged(request, n),
                    busy || disabled,
                    cx,
                )
                .compact()
                .ghost()
                .rounded_full()
                .icon(icon)
                .accessibility_label(title)
                .tooltip(title)
            };
            footer = footer
                .child(turn(
                    page.saturating_sub(1),
                    "quick.earlier",
                    ShellIcon::ChevronUp,
                    "Previous page",
                    *page == 0,
                    cx,
                ))
                .child(format!("Page {} / {pages}", page + 1))
                .child(turn(
                    page + 1,
                    "quick.later",
                    ShellIcon::ChevronDown,
                    "Next page",
                    page + 1 >= pages,
                    cx,
                ));
        } else if b.reviewed.contains(&i) && !r.quick_more && item.review_block.is_none() {
            // Leave a marked diff in place. Offer the nearest outstanding file
            // in this view without changing the order of F7 / Shift+F7.
            if let Some(target) = outstanding_file(&b.matched, i, &b.reviewed) {
                let hint = format!("Review {}", b.index.files[target].path);
                footer = footer.child(
                    change_button(
                        b,
                        "quick.pending",
                        "Next unreviewed".into(),
                        ChangeAction::Open(target),
                        busy || self.busy(),
                        cx,
                    )
                    .compact()
                    .rounded_full()
                    .icon(ShellIcon::FileDiff)
                    .tooltip(hint.clone())
                    .accessibility_label(hint),
                );
            } else if b.reviewed.len() == b.index.files.len() {
                footer = footer.child(
                    Button::new("quick.done")
                        .compact()
                        .rounded_full()
                        .icon(ShellIcon::CircleCheck)
                        .label("Done")
                        .tooltip("All files reviewed · Back to chat")
                        .accessibility_label("All files reviewed. Back to chat")
                        .on_activate(
                            busy || self.busy(),
                            cx.listener(move |v, _, w, cx| {
                                if v.summary_diff_visible() && v.current_changes_mut(key)
                                    .is_some_and(|cur| cur.version == version)
                                {
                                    v.close_quick_review(cx);
                                    v.keyboard.history.focus(w, cx);
                                }
                            }),
                        ),
                );
            }
        } else if !b.reviewed.is_empty() {
            footer = footer.child(format!("{} of {} reviewed", b.reviewed.len(), b.index.files.len()));
        }
        div()
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .child(panel.child(footer))
    }
}

#[cfg(all(test, feature = "standalone", debug_assertions))]
impl OrdinaryStartupView {
    pub(super) fn fixture_open_remaining(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let b = self.reports.browser.as_ref().unwrap();
        assert!(self.reports.quick_remaining);
        let first = review_rows(&b.matched, Some(&b.reviewed)).next().unwrap();
        assert_eq!(first, b.index.order[1]);
        self.change_action(b.key, ChangeAction::Open(first), w, cx);
    }

    pub(super) fn fixture_reopen_remaining(&mut self, cx: &mut Context<Self>) {
        let b = self.reports.browser.as_ref().unwrap();
        assert_eq!(
            b.quick_count(self.reports.quick_remaining),
            b.matched.len() - 1
        );
        self.browse_quick_files(b.key, b.version, cx);
        assert_eq!(self.reports.quick_files, Some(0));
        assert!(self.reports.quick_remaining);
    }
}

#[cfg(test)]
mod quick_review_tests {
    use super::{outstanding_file, review_position, review_rows, BTreeSet};
    #[::core::prelude::v1::test]
    fn continuation_follows_visible_order_and_returns_to_skipped_files() {
        let order = [7, 2, 6, 3, 5];
        let mut reviewed = BTreeSet::from([6, 3]);
        assert_eq!(outstanding_file(&order, 6, &reviewed), Some(5));
        reviewed.insert(5);
        assert_eq!(outstanding_file(&order, 5, &reviewed), Some(2));
        assert_eq!(outstanding_file(&order, 4, &reviewed), None);
        assert_eq!(outstanding_file(&order, 6, &BTreeSet::from(order)), None);
    }
    #[::core::prelude::v1::test]
    fn previous_next_preserve_the_displayed_file_order_without_wraparound() {
        let files = [8, 2, 0];
        assert_eq!(review_position(&files, 8, None), Some((0, None, Some(2))));
        assert_eq!(
            review_position(&files, 2, None),
            Some((1, Some(8), Some(0)))
        );
        assert_eq!(review_position(&files, 0, None), Some((2, Some(2), None)));
        assert_eq!(review_position(&files, 5, None), None);
        assert_eq!(review_position(&[], 0, None), None);
    }

    #[::core::prelude::v1::test]
    fn filtered_order_skips_marks_and_keeps_the_open_file_as_an_anchor() {
        let files = [8, 2, 5, 1, 0, 6];
        let reviewed = BTreeSet::from([8, 5, 1, 6]);
        let hide = Some(&reviewed);
        assert_eq!(review_rows(&files, hide).collect::<Vec<_>>(), [2, 0]);
        assert_eq!(review_position(&files, 2, hide), Some((0, None, Some(0))));
        assert_eq!(review_position(&files, 0, hide), Some((1, Some(2), None)));
        assert_eq!(
            review_position(&files, 5, hide),
            Some((1, Some(2), Some(0)))
        );
        assert_eq!(review_position(&files, 6, hide), Some((2, Some(0), None)));
        let all = BTreeSet::from(files);
        assert_eq!(
            review_position(&files, 1, Some(&all)),
            Some((0, None, None))
        );
        assert_eq!(review_rows(&files, Some(&all)).count(), 0);
    }
}
