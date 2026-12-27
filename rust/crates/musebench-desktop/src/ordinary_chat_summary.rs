use super::*;
use gpui_kit::component::Icon;
use musebench_platform::ordinary_profile::{
    OrdinarySavedReports, SavedReportFile, SavedReportPage, SavedReportRequest,
};

pub(super) struct Summary {
    owner: Selection,
    request: Arc<()>,
    changes: Option<Result<SummaryFiles, ()>>,
    page: usize,
    source_page: usize,
}

#[derive(Default)]
struct SummaryFiles {
    run: String,
    revision: String,
    files: Vec<SavedReportFile>,
    scope_note: Option<&'static str>,
    totals: Option<(u64, u64, bool)>,
    checked: usize,
    resume: Option<usize>,
}

const PAGE_SIZE: usize = 8;

fn summary_page(page: usize, count: usize) -> std::ops::Range<usize> {
    let start = page.min(count.saturating_sub(1) / PAGE_SIZE) * PAGE_SIZE;
    start..start.saturating_add(PAGE_SIZE).min(count)
}

// Labels are not identities. The same basename may belong to different messages.
fn source_rows(messages: &[Message]) -> Vec<(&Message, &str, bool)> {
    messages
        .iter()
        .rev()
        .flat_map(|m| m.summary_sources().map(move |(name, link)| (m, name, link)))
        .collect()
}

fn summary_pager(
    panel: &Summary,
    total: usize,
    sources: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let span = summary_page(
        if sources {
            panel.source_page
        } else {
            panel.page
        },
        total,
    );
    let current = span.start / PAGE_SIZE;
    let kind = if sources { "sources" } else { "files" };
    let nav = |id: &'static str,
               icon,
               target: usize,
               disabled: bool,
               cx: &mut Context<OrdinaryStartupView>| {
        let ticket = panel.request.clone();
        let label = format!("{id} {kind}");
        Button::new(SharedString::from(format!("summary.{kind}.{id}")))
            .ghost()
            .compact()
            .rounded_full()
            .icon(icon)
            .tooltip(label.clone())
            .accessibility_label(label)
            .on_activate(
                disabled,
                cx.listener(move |v, _, _, cx| {
                    if let Some(s) = v
                        .summary
                        .as_mut()
                        .filter(|s| Arc::ptr_eq(&s.request, &ticket))
                    {
                        if sources {
                            s.source_page = target;
                        } else {
                            s.page = target;
                        }
                        cx.notify();
                    }
                }),
            )
    };
    div()
        .flex()
        .items_center()
        .justify_between()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(nav(
            "Previous",
            ShellIcon::ChevronLeft,
            current.saturating_sub(1),
            span.start == 0,
            cx,
        ))
        .child(format!("{}–{} of {total}", span.start + 1, span.end))
        .child(nav(
            "Next",
            ShellIcon::ChevronRight,
            current + 1,
            span.end == total,
            cx,
        ))
}

fn change_totals(files: &[SavedReportFile]) -> Option<(u64, u64, bool)> {
    files
        .iter()
        .filter(|f| !f.binary)
        .try_fold((0u64, 0u64, false), |(a, d, approximate), file| {
            let (add, remove) = file.counts?;
            Some((
                a.checked_add(add)?,
                d.checked_add(remove)?,
                approximate || file.approximate,
            ))
        })
}

fn latest_files(profile: Arc<OrdinaryProfile>, owner: Selection) -> Result<SummaryFiles, ()> {
    let deadline = Instant::now() + Duration::from_secs(6);
    let project = &owner.project_id;
    let task = owner.task_id.as_deref().ok_or(())?;
    let SavedReportPage::Runs { items, .. } = OrdinarySavedReports::read(
        profile.clone(),
        project,
        task,
        &SavedReportRequest::Runs { page: 0 },
        deadline,
    )
    .map_err(|_| ())?
    else {
        return Err(());
    };
    let Some(run) = items.first() else {
        return Ok(SummaryFiles::default());
    };
    match OrdinarySavedReports::file_index(profile, project, task, &run.id, deadline) {
        Ok(SavedReportPage::Files {
            mut items,
            revision,
            scope_note,
            ..
        }) if !revision.is_empty() => {
            items.sort_by_cached_key(|file| file.path.to_lowercase());
            Ok(SummaryFiles {
                run: run.id.clone(),
                revision,
                scope_note,
                totals: change_totals(&items),
                checked: items.iter().filter(|item| item.reviewed).count(),
                // Resolve this once, off the UI thread, in the displayed order.
                resume: items.iter().position(|item| !item.reviewed),
                files: items,
            })
        }
        _ => Err(()),
    }
}

impl OrdinaryStartupView {
    pub(super) fn summary_visible(&self) -> bool {
        self.summary.as_ref().is_some_and(|s| {
            Some(&s.owner) == self.selected.as_ref() && self.selected == self.saved.sidebar.active
        })
    }

    pub(super) fn toggle_summary(&mut self, cx: &mut Context<Self>) {
        if self.summary_visible() {
            self.summary = None;
        } else {
            self.load_summary(cx);
        }
        cx.notify();
    }

    pub(super) fn refresh_visible_summary(&mut self, cx: &mut Context<Self>) {
        if self.summary_visible() {
            self.load_summary(cx);
        }
    }

    fn load_summary(&mut self, cx: &mut Context<Self>) {
        if let Some(owner) = self.selected.clone().filter(|s| {
            s.task_id.is_some()
                && Some(s) == self.saved.sidebar.active.as_ref()
                && !self.navigation.switching_chat
        }) {
            let request = Arc::new(());
            let previous = self.summary.as_ref().filter(|panel| panel.owner == owner);
            let page = previous.map_or(0, |panel| panel.page);
            let source_page = previous.map_or(0, |panel| panel.source_page);
            let revision = previous.and_then(|panel| panel.changes.as_ref()?.as_ref().ok())
                .map(|files| (files.run.clone(), files.revision.clone()));
            self.summary = Some(Summary {
                owner: owner.clone(),
                request: request.clone(),
                changes: None,
                page,
                source_page,
            });
            let profile = self.saved.profile.clone();
            let job = cx
                .background_executor()
                .spawn(async move { latest_files(profile, owner) });
            cx.spawn(async move |this, cx| {
                let files = job.await;
                let _ = this.update(cx, |view, cx| {
                    if let Some(panel) = view
                        .summary
                        .as_mut()
                        .filter(|s| Arc::ptr_eq(&s.request, &request))
                    {
                        // Only keep the current file page when it still belongs
                        // to the same capture. A new run starts at the top.
                        if let Ok(next) = &files {
                            if !revision.as_ref().is_some_and(|(run, rev)|
                                *run == next.run && *rev == next.revision)
                            {
                                panel.page = 0;
                            }
                        }
                        panel.changes = Some(files);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn open_summary_change(
        &mut self,
        ticket: &Arc<()>,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.summary_visible() || self.chat_selection_busy() || self.closing {
            return;
        }
        let Some(panel) = self
            .summary
            .as_ref()
            .filter(|s| Arc::ptr_eq(&s.request, ticket))
        else {
            return;
        };
        let Some(Ok(capture)) = &panel.changes else {
            return;
        };
        let Some(file) = capture.files.get(index) else {
            return;
        };
        let (run, revision, path) = (
            capture.run.clone(),
            capture.revision.clone(),
            file.path.clone(),
        );
        self.summary = None;
        self.open_summary_file(&run, &revision, &path, w, cx);
    }

    pub(super) fn summary_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("ordinary.chat.summary")
            .ghost()
            .icon(ShellIcon::ListChecks)
            .selected(self.summary_visible())
            .tooltip("Summary · Ctrl+.")
            .accessibility_label("Toggle chat summary")
            .on_activate(
                self.navigation.switching_chat,
                cx.listener(|v, _, _, cx| v.toggle_summary(cx)),
            )
    }

    pub(super) fn summary_panel(&self, width: Pixels, cx: &mut Context<Self>) -> Div {
        let summary = self.summary.as_ref().unwrap();
        let muted = cx.theme().muted_foreground;
        let title = |name: &'static str| {
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .mt_4()
                .mb_2()
                .child(name)
        };
        let entry = |icon, label: String| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .py_1()
                .child(Icon::new(icon).size(px(15.)).text_color(muted).flex_none())
                .child(div().min_w_0().flex_1().truncate().child(label))
        };
        let empty = |text: &'static str| div().py_1().text_color(muted).child(text);
        let mut body = div()
            .id("summary.scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .text_size(px(13.))
            .pb_3()
            .child(title("Changes"));
        let project = self
            .saved
            .sidebar
            .projects
            .iter()
            .chain(self.saved.sidebar.project_focus.iter())
            .find(|p| p.id == summary.owner.project_id);
        body = match &summary.changes {
            None => body.child(
                div()
                    .my_2()
                    .rounded_full()
                    .h(px(4.))
                    .w(px(76.))
                    .bg(cx.theme().border),
            ),
            Some(Err(())) => body.child(empty("Couldn’t load changes")).child(
                Button::new("summary.retry")
                    .ghost()
                    .compact()
                    .label("Try again")
                    .on_activate(
                        self.chat_selection_busy(),
                        cx.listener(|v, _, _, cx| v.refresh_visible_summary(cx)),
                    ),
            ),
            Some(Ok(files)) if files.files.is_empty() => {
                body.child(empty(files.scope_note.unwrap_or("No saved changes")))
            }
            Some(Ok(capture)) => {
                let n = capture.files.len();
                let span = summary_page(summary.page, n);
                let ticket = &summary.request;
                let mut stats = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(muted)
                    .child(format!(
                        "Last run · {n} {}",
                        if n == 1 { "file" } else { "files" }
                    ));
                if let Some((a, d, estimated)) =
                    capture.totals.filter(|(a, d, _)| *a != 0 || *d != 0)
                {
                    stats = stats
                        .child(div().flex_1())
                        .child(super::reports::delta_label(a, d, estimated, cx));
                }
                let mut overview = div()
                    .rounded(px(14.))
                    .bg(cx.theme().muted.opacity(0.52))
                    .p_3()
                    .mb_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(stats);
                if let Some(note) = capture.scope_note {
                    overview = overview.child(div().text_xs().text_color(muted).child(note));
                }
                if capture.checked > 0 {
                    overview = overview
                        .child(
                            div()
                                .text_xs()
                                .child(format!("{} of {n} reviewed", capture.checked)),
                        )
                        .child(
                            div()
                                .h(px(3.))
                                .w_full()
                                .rounded_full()
                                .bg(cx.theme().border)
                                .child(interaction_motion::review_fill(capture.checked as f32 / n as f32, cx)),
                        );
                }
                if let Some(index) = capture.resume {
                    let ticket = ticket.clone();
                    let label = if capture.checked == 0 { "Review changes" } else { "Continue review" };
                    let hint = format!("{label} · {}", capture.files[index].path);
                    overview = overview.child(
                        Button::new("summary.resume")
                            .primary()
                            .rounded_full()
                            .w_full()
                            .icon(ShellIcon::FileDiff)
                            .label(label)
                            .tooltip(hint.clone())
                            .accessibility_label(hint)
                            .on_activate(
                                self.chat_selection_busy() || self.closing,
                                cx.listener(move |v, _, w, cx| v.open_summary_change(&ticket, index, w, cx)),
                            ),
                    );
                }
                body = body.child(overview);
                for index in span.clone() {
                    let file = &capture.files[index];
                    let ticket = ticket.clone();
                    let name = file.path.rsplit('/').next().unwrap_or(&file.path);
                    let mut row = div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .w_full()
                        .gap_2()
                        .text_size(px(12.));
                    row = if file.reviewed {
                        row.child(
                            Icon::new(ShellIcon::CircleCheck)
                                .size(px(14.))
                                .text_color(cx.theme().primary)
                                .flex_none(),
                        )
                    } else {
                        row.child(
                            Icon::new(ShellIcon::FileDiff)
                                .size(px(14.))
                                .text_color(muted)
                                .flex_none(),
                        )
                    };
                    row = row.child(div().flex_1().min_w_0().truncate().child(name.to_owned()));
                    if let Some((added, removed)) = file.counts {
                        row = row.child(super::reports::delta_label(
                            added,
                            removed,
                            file.approximate,
                            cx,
                        ));
                    }
                    let status = if file.reviewed {
                        "Reviewed"
                    } else {
                        &file.status
                    };
                    body = body.child(
                        Button::new(("summary.change", index))
                            .ghost()
                            .rounded_lg()
                            .w_full()
                            .px_1()
                            .justify_start()
                            .tooltip(format!("{} · {status}", file.path))
                            .accessibility_label(format!("Review {} · {status}", file.path))
                            .child(row)
                            .on_activate(
                                self.chat_selection_busy(),
                                cx.listener(move |v, _, w, cx| {
                                    v.open_summary_change(&ticket, index, w, cx)
                                }),
                            ),
                    );
                }
                if n > PAGE_SIZE {
                    body = body.child(summary_pager(summary, n, false, cx));
                }
                body
            }
        };
        let agents = self.summary_agents();
        if !agents.is_empty() {
            body = body
                .child(title("Agents"))
                .child(div().flex().items_center().gap_2().pb_2()
                    .child(Icon::new(ShellIcon::Layers).size(px(15.)).text_color(muted).flex_none())
                    .child(div().flex_1().min_w_0().child(agents.join("  ·  "))))
                .child(self.room_button(cx).rounded_full().w_full());
        }
        let sources = source_rows(&self.messages);
        if !sources.is_empty() {
            body = body.child(title("Sources").flex().items_center().gap_2()
                .child(div().text_xs().text_color(muted).child(sources.len().to_string())));
            for i in summary_page(summary.source_page, sources.len()) {
                let (message, name, link) = sources[i];
                let ticket = summary.request.clone();
                let id = message.id.clone();
                let revision = message.response_revision().to_owned();
                let label = format!("Jump to message · {name}");
                let icon = if link {
                    ShellIcon::Globe
                } else {
                    ShellIcon::NotebookPen
                };
                body = body.child(
                    Button::new(("summary.source", i))
                        .ghost()
                        .rounded_lg()
                        .w_full()
                        .px_1()
                        .justify_start()
                        .tooltip(label.clone())
                        .accessibility_label(label)
                        .child(entry(icon, name.to_owned()).w_full())
                        .on_activate(
                            self.chat_selection_busy(),
                            cx.listener(move |v, _, w, cx| {
                                // Never open an untrusted URL or path from a label. Return
                                // to the verified message with the original preview controls.
                                if !v.summary_visible()
                                    || v.workspace_read_pending()
                                    || v.summary
                                        .as_ref()
                                        .is_none_or(|s| !Arc::ptr_eq(&s.request, &ticket))
                                {
                                    return;
                                }
                                let Some(index) = v.messages.iter().position(|m| {
                                    m.id == id && m.response_revision() == revision && !m.omitted()
                                }) else {
                                    return;
                                };
                                if v.summary_diff_visible() {
                                    v.close_quick_review(cx);
                                }
                                v.summary = None;
                                v.keyboard.history.focus(w, cx);
                                v.history_viewport.state.scroll_to(ListOffset {
                                    item_ix: index,
                                    offset_in_item: px(0.),
                                });
                                cx.notify();
                            }),
                        ),
                );
            }
            if sources.len() > PAGE_SIZE {
                body = body.child(summary_pager(summary, sources.len(), true, cx));
            }
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .bg(cx.theme().background)
            .border_l_1()
            .border_color(cx.theme().border)
            .px_4()
            .pt_2()
            .pb_3()
            .ml_2()
            .w(px(288.).min((width - px(32.)).max(px(0.))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().flex_1().min_w_0()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("Summary"))
                        .children(project.map(|p| entry(ShellIcon::FolderOpen, p.name.clone())
                            .text_xs().text_color(muted))))
                    .child(
                        Button::new("summary.close")
                            .ghost()
                            .compact()
                            .rounded_full()
                            .icon(ShellIcon::X)
                            .tooltip("Close summary · Esc")
                            .accessibility_label("Close summary")
                            .on_activate(
                                false,
                                cx.listener(|v, _, _, cx| {
                                    v.summary = None;
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .child(body);
        if width < px(912.) {
            panel = panel
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .shadow_lg()
                .occlude();
        }
        panel
    }
}

#[cfg(all(test, feature = "standalone", debug_assertions))]
impl OrdinaryStartupView {
    pub(super) fn fixture_summary_ready(&self) -> bool {
        self.summary_visible() && self.summary.as_ref().is_some_and(|s| s.changes.is_some())
    }
    pub(super) fn fixture_reviewed_count(&self) -> usize {
        self.summary
            .as_ref()
            .unwrap()
            .changes
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .checked
    }
    pub(super) fn fixture_open_first_change(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let summary = self.summary.as_ref().unwrap();
        let capture = summary.changes.as_ref().unwrap().as_ref().unwrap();
        assert!(capture.files.len() >= 2);
        let token = summary.request.clone();
        self.open_summary_change(&token, 0, w, cx);
    }
}

#[cfg(test)]
mod summary_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn summary_sources_keep_distinct_messages_and_skip_unverified_attachments() {
        let message = |id: &str, unverified: bool| -> Message {
            serde_json::from_value(serde_json::json!({
                "id":id,"role":"user","text":"read this","revision":"r","textLength":9,"offset":0,
                "attachments":[{"kind":"text","name":"readme.md"}],
                "unverifiedAttachments":unverified
            }))
            .unwrap()
        };
        let messages = [message("a", false), message("b", true), message("c", false)];
        let rows = source_rows(&messages);
        assert_eq!(
            rows.iter()
                .map(|(m, _, _)| m.id.as_str())
                .collect::<Vec<_>>(),
            ["c", "a"]
        );
    }

    #[::core::prelude::v1::test]
    fn summary_file_pages_handle_a_large_project_without_rendering_the_whole_index() {
        assert_eq!(summary_page(0, 0), 0..0);
        assert_eq!(summary_page(0, 100_000), 0..PAGE_SIZE);
        assert_eq!(summary_page(1, 9), 8..9);
        assert_eq!(summary_page(usize::MAX, 100_000), 99_992..100_000);
    }
    #[::core::prelude::v1::test]
    fn summary_counts_never_invent_totals_for_unmeasured_files() {
        let file = |counts| SavedReportFile {
            path: "file.rs".into(),
            status: "modified".into(),
            counts,
            approximate: false,
            binary: false,
            review_token: None,
            review_block: None,
            reviewed: false,
            feedback_lines: None,
        };
        assert_eq!(
            change_totals(&[file(Some((1, 2))), file(Some((2, 3)))]),
            Some((3, 5, false))
        );
        assert_eq!(change_totals(&[file(Some((1, 2))), file(None)]), None);
        assert_eq!(
            change_totals(&[file(Some((u64::MAX, 2))), file(Some((1, 0)))]),
            None
        );
    }
}
