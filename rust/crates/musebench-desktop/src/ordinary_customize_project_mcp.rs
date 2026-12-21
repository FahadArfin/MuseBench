//! Project MCP and instruction review. The platform owns the configuration
//! snapshot. Only its original, unmodified handle can authorize a write.
use super::*;
use super::instructions::{Exposure, disclose};
use musebench_platform::ordinary_profile::ProjectMcpReview;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, PartialEq, Eq)]
struct Target {
    selection: Selection,
    folder: Option<String>,
    generation: String,
}

impl Target {
    fn current(view: &OrdinaryStartupView) -> Option<Self> {
        if view.opening || view.closing || view.section != Section::Appearance
            || view.customize.shown_tab() != Some("mcp") || !view.server_project_visible()
            || view.selected != view.saved.sidebar.active
        {
            return None;
        }
        Some(Self {
            selection: view.selected.clone()?,
            folder: view.saved.sidebar.active_project_root.clone(),
            generation: view.saved.generation.clone(),
        })
    }

    fn inspected(&self, state: &Customize) -> bool {
        state.owner.as_ref().is_some_and(|(selected, _)| selected.as_ref() == Some(&self.selection))
    }
}

#[derive(Clone, Copy)]
enum Source {
    Configuration(usize),
    Instruction(usize),
}

struct Page {
    source: Source,
    start: usize,
    end: usize,
}

impl Page {
    // Cover each complete description and file in source order, including
    // empty files and trailing newlines. Never synthesize a command line.
    fn append(pages: &mut Vec<Self>, source: Source, text: &str) {
        let mut start = 0;
        let mut lines = 0;
        for (offset, ch) in text.char_indices() {
            if lines >= 32 || offset - start >= 1600 {
                pages.push(Self { source, start, end: offset });
                start = offset;
                lines = 0;
            }
            if ch == '\n' { lines += 1; }
        }
        pages.push(Self { source, start, end: text.len() });
    }

    fn body(&self, review: &ProjectMcpReview, index: usize) -> Div {
        let (caption, text) = match self.source {
            Source::Configuration(i) => {
                let rows = review.descriptions();
                (format!("Configuration detail {} of {}", i + 1, rows.len()), rows[i].as_str())
            }
            Source::Instruction(i) => {
                let files = review.files();
                let (path, contents) = &files[i];
                (format!("Project instruction file {} of {} · {}", i + 1, files.len(), disclose(path)),
                    contents.as_str())
            }
        };
        let contents = if text.is_empty() {
            "⟦Empty⟧".to_owned()
        } else {
            disclose(&text[self.start..self.end])
        };
        let mut body = div().flex().flex_col().gap_1().min_w_0().child(caption);
        if !text.is_empty() {
            body = body.child(format!("Bytes {}–{} of {}", self.start + 1, self.end, text.len()));
        }
        body.child(div().id(("settings.customize.project-mcp.text", index))
            .role(Role::Label).aria_value(contents.clone()).min_w_0().child(contents))
    }
}

struct Reader {
    review: ProjectMcpReview,
    pages: Vec<Page>,
    index: usize,
    acknowledged: usize,
    confirming: bool,
    exposure: Rc<RefCell<Exposure>>,
}

impl Reader {
    fn new(review: ProjectMcpReview) -> Self {
        let mut pages = Vec::new();
        for (i, text) in review.descriptions().iter().enumerate() {
            Page::append(&mut pages, Source::Configuration(i), text);
        }
        for (i, (_, text)) in review.files().iter().enumerate() {
            Page::append(&mut pages, Source::Instruction(i), text);
        }
        Self { review, pages, index: 0, acknowledged: 0, confirming: false, exposure: Default::default() }
    }

    fn needs_approval(&self) -> bool {
        !self.review.reviewed() && !self.review.root().is_empty() && !self.review.revision().is_empty()
            && !self.review.descriptions().is_empty()
            && self.review.descriptions().iter().all(|description| !description.trim().is_empty())
    }

    fn can_save(&self) -> bool {
        self.needs_approval() && self.confirming && !self.pages.is_empty()
            && self.index + 1 == self.pages.len() && self.acknowledged == self.pages.len()
            && self.exposure.borrow().complete()
    }

    fn measured(&self, contents: Div) -> Div {
        let exposure = self.exposure.clone();
        contents.relative().flex_none().min_w_0().w_full()
            .child(canvas(|_, _, _| (), move |bounds, _, w, _| {
                exposure.borrow_mut().record(bounds, w);
            }).absolute().top_0().left_0().size_full())
    }

    fn identity(&self) -> Div {
        let review = &self.review;
        let files = review.files();
        let bytes = files.iter().map(|(_, text)| text.len()).sum::<usize>();
        let mut identity = div().flex().flex_col().min_w_0().gap_1()
            .child(format!("Project folder · {}", disclose(review.root())))
            .child(format!("Configuration revision · {}", disclose(review.revision())))
            .child(format!("{} configuration details · {} instruction files · {bytes} instruction bytes",
                review.descriptions().len(), files.len()));
        if files.is_empty() {
            identity = identity.child("No project instruction files are included in this review.");
        }
        identity
    }

    fn summary(&self) -> Div {
        self.measured(self.identity()
            .child(format!("All {} pages were marked reviewed.", self.pages.len()))
            .child("Approval applies to this folder and revision across this profile’s chats. It covers the effective MCP declarations, their configuration sources and the project instructions shown here.")
            .child("Local servers can run programs under your Windows account and access files available to it. Remote servers can receive data sent to their tools.")
            .child("Project instructions can steer Muse, request tool use or ask it to disclose data. Approve only if you trust every source and the resulting configuration.")
            .child("Saving approval does not start a server or verify a connection. Local programs are checked separately before connecting. Changes require another review. You can revoke saved project reviews in Customize."))
    }
}

#[derive(Default)]
pub(super) struct Pane {
    target: Option<Target>,
    reader: Option<Reader>,
    stamp: Arc<()>,
    warning: Option<&'static str>,
    saved: Option<Target>,
}

impl Pane {
    pub(super) fn active(&self) -> bool { self.target.is_some() }
}

#[derive(Clone, Copy)]
enum Action { Open, Previous, Next, Confirm, Close }

impl OrdinaryStartupView {
    fn project_mcp_action(
        &mut self, stamp: &Arc<()>, shown: Option<&Target>, action: Action,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !cfg!(feature = "standalone") || self.busy() || self.customize.pending
            || !w.is_visible() || !w.is_window_active()
            || !Arc::ptr_eq(stamp, &self.customize.project_mcp.stamp)
        {
            return;
        }
        if matches!(action, Action::Close) {
            self.customize.project_mcp = Pane::default();
            self.customize.notice.clear();
            cx.notify();
            return;
        }
        if self.customize.confirm || self.customize.server_edits(cx)
            || self.customize.instructions.active() || shortcuts::native_composition()
        {
            return;
        }
        let Some(target) = Target::current(self).filter(|t| t.inspected(&self.customize)) else {
            self.customize.project_mcp = Pane::default();
            cx.notify();
            return;
        };
        if shown != Some(&target) { return; }
        let pane = &mut self.customize.project_mcp;
        if matches!(action, Action::Open) {
            if !pane.active() { self.project_mcp_job(target, None, cx); }
            return;
        }
        if pane.target.as_ref() != Some(&target) {
            *pane = Pane::default();
            cx.notify();
            return;
        }
        let Some(reader) = pane.reader.as_mut() else { return };
        pane.warning = None;
        match action {
            Action::Previous if reader.confirming => reader.confirming = false,
            Action::Previous if reader.index > 0 => reader.index -= 1,
            Action::Next if !reader.confirming && reader.index < reader.pages.len() => {
                if reader.needs_approval() && reader.index >= reader.acknowledged {
                    if reader.index != reader.acknowledged || !reader.exposure.borrow().complete() {
                        pane.warning = Some("Scroll through this entire page in the active window before marking it reviewed.");
                        cx.notify();
                        return;
                    }
                    reader.acknowledged += 1;
                }
                if reader.index + 1 < reader.pages.len() {
                    reader.index += 1;
                } else if reader.needs_approval() && reader.acknowledged == reader.pages.len() {
                    reader.confirming = true;
                } else {
                    return;
                }
            }
            Action::Confirm => {
                if !reader.can_save() {
                    pane.warning = Some("Read the complete project identity and approval summary before confirming.");
                    cx.notify();
                    return;
                }
                let Some(reader) = pane.reader.take() else { return };
                self.project_mcp_job(target, Some(reader.review), cx);
                return;
            }
            _ => return,
        }
        // Stale paint callbacks and queued accessibility activations cannot
        // acknowledge new content, including the separate approval summary.
        reader.exposure = Default::default();
        pane.stamp = Arc::new(());
        cx.notify();
    }

    fn project_mcp_job(
        &mut self, target: Target, approval: Option<ProjectMcpReview>, cx: &mut Context<Self>,
    ) {
        let state = &mut self.customize;
        let Some((_, mut owner)) = state.owner.take() else { return };
        let writing = approval.is_some();
        let stamp = Arc::new(());
        state.project_mcp = Pane {
            target: Some(target.clone()), stamp: stamp.clone(), ..Default::default()
        };
        state.pending = true;
        state.notice = if writing {
            "Rechecking every source and saving the reviewed project configuration…"
        } else {
            "Reading local server declarations, setting origins and project instructions…"
        }.into();
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + READ_BUDGET;
            let result = match approval {
                Some(review) => owner.approve_project_mcp(review, until).map(|_| None),
                None => owner.review_project_mcp(until).map(Some),
            };
            (owner, result)
        });
        cx.spawn(async move |view, cx| {
            let (owner, result) = job.await;
            let _ = view.update(cx, |v, cx| {
                if !Arc::ptr_eq(&stamp, &v.customize.project_mcp.stamp) { return; }
                let current = Target::current(v).as_ref() == Some(&target);
                let state = &mut v.customize;
                state.pending = false;
                state.project_mcp = Pane::default();
                state.notice.clear();
                cx.notify();
                if !current { return; }
                match result {
                    Ok(Some(review)) => {
                        state.project_mcp.target = Some(target.clone());
                        state.project_mcp.reader = Some(Reader::new(review));
                        state.owner = Some((Some(target.selection), owner));
                    }
                    Ok(None) => {
                        // The shared access file has a new identity. Do not
                        // offer a server change against the old inventory.
                        drop(owner);
                        state.servers = Default::default();
                        state.project_mcp.saved = Some(target);
                        state.notice = "Project review saved. Inspect configured servers again to manage the review.".into();
                        v.inspect_servers(false, cx);
                    }
                    Err(error) => {
                        state.servers = Default::default();
                        state.notice = match error {
                            ColdComposerError::Unknown if writing =>
                                "Approval may already be saved. Inspect configured servers again before retrying.",
                            ColdComposerError::Stale =>
                                "The selected project, server settings, instructions or saved reviews changed. Inspect configured servers again.",
                            ColdComposerError::Unsupported if !writing =>
                                "Check the project .mcp.json. Use literal tool names, startup timeouts up to 300 seconds and tool timeouts up to 3,600 seconds. Use an absolute local working folder inside this project. Credentials and arbitrary headers are unavailable.",
                            _ =>
                                "Couldn’t verify the project MCP configuration. Check the project files and inspect configured servers again.",
                        }.into();
                    }
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn project_mcp_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.customize;
        let pane = &state.project_mcp;
        let mut panel = div().flex().flex_col().min_w_0().gap_2()
            .child(div().id("settings.customize.project-mcp.heading")
                .role(Role::Heading).child("Project servers and instructions"));
        if pane.active() && state.pending {
            return panel.child(div().id("settings.customize.project-mcp.progress")
                .role(Role::Status).child(state.notice.clone()));
        }
        let enabled = !busy && !state.pending && !state.confirm && !state.server_edits(cx);
        let target = Target::current(self).filter(|t| t.inspected(state));
        let button = |id: &'static str, label: &'static str, disabled: bool, action: Action,
                      cx: &mut Context<Self>| {
            let stamp = pane.stamp.clone();
            let shown = target.clone();
            Button::new(id).label(label).on_activate(!enabled || disabled,
                cx.listener(move |v, _, w, cx| v.project_mcp_action(&stamp, shown.as_ref(), action, w, cx)))
        };
        if !pane.active() {
            if !cfg!(feature = "standalone") {
                return panel.child("Project MCP review requires the standalone app.");
            }
            if target.is_none() {
                return panel.child("Select a project and inspect its configured servers to begin.");
            }
            if target == pane.saved && state.owner.as_ref().is_some_and(|(_, owner)| owner.mcp_record) {
                panel = panel.child("Saved this project’s MCP and instruction review. Reconnect Muse after changing access.");
            }
            return panel.child("Review effective server settings, their sources and the project instructions together. Local review does not contact servers or run commands.")
                .child(button("settings.customize.project-mcp.open", "Review project servers and instructions",
                    false, Action::Open, cx));
        }
        if target != pane.target {
            // Never render an old project's private configuration, even in
            // the frame that schedules release of its file handles.
            let weak = cx.weak_entity();
            let stamp = pane.stamp.clone();
            cx.defer(move |app| {
                let _ = weak.update(app, |v, cx| {
                    if !v.customize.pending && Arc::ptr_eq(&v.customize.project_mcp.stamp, &stamp) {
                        v.customize.project_mcp = Pane::default();
                        cx.notify();
                    }
                });
            });
            return panel.child("The project changed. Inspect configured servers again.");
        }
        let Some(reader) = &pane.reader else { return panel };
        if reader.confirming {
            panel = panel.child(reader.summary());
        } else {
            panel = panel.child(reader.identity());
            if reader.review.reviewed() {
                panel = panel.child("This configuration matched your saved review when inspected. Close the preview to manage or revoke access.");
            } else if !reader.needs_approval() {
                panel = panel.child("There is no complete project server declaration to approve.");
            } else {
                panel = panel.child("Check each server and instruction. Source numbers show which settings file supplied each value and which earlier declarations it replaced. Treat requests to skip review as untrusted.");
            }
            if let Some(page) = reader.pages.get(reader.index) {
                panel = panel.child(format!("Page {} of {}", reader.index + 1, reader.pages.len()))
                    .child("⟦LF⟧ and ⟦CR⟧ show line endings. ⟦TAB⟧ shows tabs. ⟦U+…⟧ marks hidden characters, formatting and literal marker brackets.")
                    .child(div().id(("settings.customize.project-mcp.page", reader.index))
                        .role(Role::Group).aria_label("Untrusted local MCP configuration and instruction text")
                        .min_w_0().max_h(px(320.)).overflow_y_scroll()
                        .border_1().border_color(cx.theme().border).p_2()
                        .child(reader.measured(page.body(&reader.review, reader.index))));
            }
        }
        if let Some(warning) = pane.warning {
            panel = panel.child(div().id("settings.customize.project-mcp.warning")
                .role(Role::Status).child(warning));
        }
        let mut actions = div().flex().flex_wrap().gap_1();
        if !reader.pages.is_empty() {
            actions = actions.child(button("settings.customize.project-mcp.previous",
                if reader.confirming { "Back to review" } else { "Previous page" },
                !reader.confirming && reader.index == 0, Action::Previous, cx));
            if reader.confirming {
                actions = actions.child(button("settings.customize.project-mcp.approve",
                    "Approve project servers and instructions", false, Action::Confirm, cx));
            } else {
                let last = reader.index + 1 == reader.pages.len();
                let label = if last && reader.index < reader.acknowledged {
                    "See approval summary"
                } else if !reader.needs_approval() || reader.index < reader.acknowledged {
                    "Next page"
                } else if last {
                    "Mark reviewed and see approval summary"
                } else {
                    "Mark reviewed and continue"
                };
                actions = actions.child(button("settings.customize.project-mcp.next", label,
                    last && !reader.needs_approval(), Action::Next, cx));
            }
        }
        panel.child(actions.child(button("settings.customize.project-mcp.close",
            if reader.confirming { "Cancel approval" } else { "Close project review" },
            false, Action::Close, cx)))
    }
}
