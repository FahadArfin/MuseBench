use super::*;
use gpui_kit::component::Icon;
use musebench_platform::ordinary_profile::{
    OrdinarySavedReports, SavedReportFile, SavedReportPage, SavedReportRequest,
};

pub(super) struct Summary {
    owner: Selection,
    request: Arc<()>,
    changes: Option<Result<SummaryFiles, ()>>,
}

#[derive(Default)]
struct SummaryFiles {
    run:String,
    revision:String,
    files:Vec<SavedReportFile>,
}

fn latest_files(
    profile: Arc<OrdinaryProfile>,
    owner: Selection,
) -> Result<SummaryFiles, ()> {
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
        Ok(SavedReportPage::Files { items, revision, .. }) => Ok(SummaryFiles {run:run.id.clone(),revision,files:items}),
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
        } else if let Some(owner) = self.selected.clone().filter(|s| {
            s.task_id.is_some()
                && Some(s) == self.saved.sidebar.active.as_ref()
                && !self.navigation.switching_chat
        }) {
            let request = Arc::new(());
            self.summary = Some(Summary {
                owner: owner.clone(),
                request: request.clone(),
                changes: None,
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
                        panel.changes = Some(files);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn summary_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("ordinary.chat.summary")
            .ghost()
            .icon(ShellIcon::ListChecks)
            .selected(self.summary_visible())
            .tooltip("Summary · Ctrl+Shift+S")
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
                .text_color(muted)
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .mt_4()
                .mb_1()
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
        if let Some(project) = self
            .saved
            .sidebar
            .projects
            .iter()
            .find(|p| p.id == summary.owner.project_id)
        {
            body = body.child(entry(ShellIcon::FolderOpen, project.name.clone()));
        }
        body = match &summary.changes {
            None => body.child(div().my_2().rounded_full().h(px(4.)).w(px(76.)).bg(cx.theme().border)),
            Some(Err(())) => body.child(empty("Changes unavailable")),
            Some(Ok(files)) if files.files.is_empty() => body.child(empty("No saved changes")),
            Some(Ok(capture)) => {
                let n = capture.files.len();
                body = body.child(div().text_xs().py_1().text_color(muted)
                    .child(format!("Last saved run · {n} {}",if n==1{"file"}else{"files"})));
                for (index,file) in capture.files.iter().enumerate() {
                    let mut row = entry(ShellIcon::FileDiff, file.path.clone());
                    if let Some((added, removed)) = file.counts {
                        let prefix = if file.approximate { "~" } else { "" };
                        row = row
                            .child(
                                div()
                                    .text_color(rgb(0x39be91))
                                    .child(format!("{prefix}+{added}")),
                            )
                            .child(div().text_color(rgb(0xf57870)).child(format!("-{removed}")));
                    }
                    let ticket=summary.request.clone();
                    let path=file.path.clone();
                    let run=capture.run.clone();
                    let revision=capture.revision.clone();
                    body=body.child(Button::new(("summary.change",index)).ghost().rounded_lg().w_full()
                        .px_1().justify_start().tooltip(path.clone()).accessibility_label(format!("Review {path}"))
                        .child(row.w_full()).on_activate(self.chat_selection_busy() || revision.is_empty(),
                            cx.listener(move|v,_,w,cx|{
                                if !v.summary_visible() || !v.summary.as_ref().is_some_and(|s|Arc::ptr_eq(&s.request,&ticket))
                                    || v.chat_selection_busy() || v.closing {return;}
                                v.summary=None;
                                v.open_summary_file(&run,&revision,&path,w,cx);
                            })));
                }
                body
            }
        };
        let agents = self.summary_agents();
        body = body.child(title("Subagents"));
        body = if agents.is_empty() {
            body.child(empty("No subagents"))
        } else {
            body.child(entry(ShellIcon::Layers, agents.join("  ·  ")))
                .child(self.room_button(cx))
        };
        body = body.child(title("Sources"));
        let mut seen = std::collections::HashSet::new();
        for source in self.messages.iter().rev().flat_map(|m| m.summary_sources()) {
            if seen.insert(source) {
                body = body.child(entry(
                    if source.1 {
                        ShellIcon::Globe
                    } else {
                        ShellIcon::NotebookPen
                    },
                    source.0.to_owned(),
                ));
            }
        }
        if seen.is_empty() {
            body = body.child(empty("No sources"));
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .bg(cx.theme().background)
            .border_l_1()
            .border_color(cx.theme().border)
            .px_4().pt_2().pb_3()
            .ml_2()
            .w(px(288.).min((width - px(32.)).max(px(0.))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Summary"))
                    .child(
                        Button::new("summary.close")
                            .ghost()
                            .compact()
                            .icon(ShellIcon::X)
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
            panel = panel.absolute().right_0().top_0().bottom_0().shadow_lg().occlude();
        }
        panel
    }
}
