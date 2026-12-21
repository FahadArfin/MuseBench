//! Project trust is tied to the original owner and its complete file snapshot.
//! Never turn a visited page, a path or the displayed digest into a grant.
use super::*;
use musebench_platform::ordinary_profile::ProjectInstructionReview;
use std::{cell::RefCell, rc::Rc};

#[path = "ordinary_instruction_audit.rs"]
mod audit;

#[derive(Clone, PartialEq, Eq)]
struct Target {
    selection: Selection,
    folder: Option<String>,
    generation: String,
}

impl Target {
    fn current(view: &OrdinaryStartupView) -> Option<Self> {
        if view.closing || view.opening || view.section != Section::Appearance
            || view.customize.shown_tab() != Some("skills")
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
        state.owner.as_ref().is_some_and(|(selected, owner)| {
            selected.as_ref() == Some(&self.selection) && !owner.mcp_record
        })
    }
}

// Escape the delimiters themselves. A literal marker in a file cannot
// masquerade as a substitution made by this viewer. Paths use the same rules.
pub(super) fn disclose(text: &str) -> String {
    use std::fmt::Write;
    let mut output = String::new();
    for ch in text.chars() {
        match ch {
            '\n' => output.push_str("⟦LF⟧\n"),
            '\r' => output.push_str("⟦CR⟧"),
            '\t' => output.push_str("⟦TAB⟧"),
            c if c.is_control() || (c != ' ' && c.is_whitespace()) || matches!(c,
                '⟦' | '⟧' | '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}'
                | '\u{6dd}' | '\u{70f}' | '\u{890}' | '\u{891}' | '\u{8e2}' | '\u{115f}' | '\u{1160}'
                | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
                | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}'
                | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}'
            ) => { let _ = write!(output, "⟦U+{:04X}⟧", c as u32); }
            c => output.push(c),
        }
    }
    output
}

struct Page {
    file: usize,
    start: usize,
    end: usize,
}

// Split only at UTF-8 scalar boundaries. Page ranges cover every source
// byte once, and an empty file gets its own page and acknowledgement.
fn paginate(review: &ProjectInstructionReview) -> Vec<Page> {
    let mut pages = Vec::new();
    for (file, (_, text)) in review.files().iter().enumerate() {
        let mut start = 0;
        let mut lines = 0;
        for (offset, ch) in text.char_indices() {
            if lines >= 32 || offset - start >= 1600 {
                pages.push(Page { file, start, end: offset });
                start = offset;
                lines = 0;
            }
            if ch == '\n' { lines += 1; }
        }
        pages.push(Page { file, start, end: text.len() });
    }
    pages
}

// A mounted page can still be below a settings viewport or partly scrolled
// out. Track the union of the slices actually painted in the active window.
// A reflow invalidates the previous measurements for this page.
#[derive(Default)]
pub(super) struct Exposure {
    width: f32,
    height: f32,
    bands: Vec<(f32, f32)>,
}

impl Exposure {
    pub(super) fn record(&mut self, bounds: Bounds<Pixels>, w: &Window) {
        if !w.is_visible() || !w.is_window_active() { return; }
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height);
        if width <= 0. || height <= 0. || !width.is_finite() || !height.is_finite() { return; }
        if self.width != width || self.height != height {
            self.width = width;
            self.height = height;
            self.bands.clear();
        }
        let clip = bounds.intersect(&w.content_mask().bounds)
            .intersect(&Bounds::new(point(px(0.), px(0.)), w.viewport_size()));
        if clip.size.height <= px(0.) || f32::from(clip.size.width) + 1. < width { return; }
        let mut top = f32::from(clip.top() - bounds.top()).max(0.);
        let mut bottom = f32::from(clip.bottom() - bounds.top()).min(height);
        self.bands.retain(|&(a, b)| {
            if a > bottom + 1. || b + 1. < top { return true; }
            top = top.min(a);
            bottom = bottom.max(b);
            false
        });
        self.bands.push((top, bottom));
    }

    pub(super) fn complete(&self) -> bool {
        self.height > 0. && self.bands.iter().any(|&(a,b)| a <= 1. && b + 1. >= self.height)
    }
}

struct Reader {
    review: ProjectInstructionReview,
    audit: audit::Audit,
    show_audit: bool,
    pages: Vec<Page>,
    index: usize,
    acknowledged: usize,
    confirming: bool,
    exposure: Rc<RefCell<Exposure>>,
}

impl Reader {
    fn new(review: ProjectInstructionReview) -> Self {
        let pages = paginate(&review);
        Self {
            audit: audit::inspect(review.files()),
            show_audit: false,
            review, pages, index: 0, acknowledged: 0,
            confirming: false, exposure: Default::default(),
        }
    }

    fn source_audit(&self, cx: &App) -> Stateful<Div> {
        let audit = &self.audit;
        let mut list = div().id("settings.customize.instructions.sources")
            .role(Role::Group).aria_label("Project instruction source audit")
            .flex().flex_col().gap_1().min_w_0().max_h(px(210.)).overflow_y_scroll()
            .border_1().border_color(cx.theme().border).p_2()
            .child("Project snapshot only. Labels come from file paths. Personal and parent rules are outside this review. Reopen to check for changes.")
            .child("Review order follows the project scan. The CLI has not confirmed which files it loaded or how it resolves competing instructions.")
            .child(format!("Root guides · {}   Duplicate Markdown documents · {}", audit.root_guides, audit.duplicates))
            .child(format!("Duplicate decoded source documents across included file types · {}", audit.source_duplicates))
            .child(format!("Markdown files · {}   Shared lines · {}", audit.markdown_files, audit.repeated))
            .child(format!("Counts distinct lines identical across Markdown files, including spacing, with at least {} characters after trimming. Code and examples can repeat too.", audit::MIN_CHARS));
        if audit.repeated > audit.examples.len() {
            list = list.child(format!("Showing the first {} matches.", audit.examples.len()));
        }
        for (a, b) in &audit.examples {
            list = list.child(format!("File {}, line {} ↔ File {}, line {}", a.file, a.line, b.file, b.line));
        }
        let mut first = 0;
        for (i, (name, text)) in self.review.files().iter().enumerate() {
            use sha2::{Digest, Sha256};
            let content_hash = format!("{:x}", Sha256::digest(text.as_bytes()));
            let end = first + self.pages[first..].iter().take_while(|page| page.file == i).count();
            let range = if first + 1 == end {
                format!("Page {end}")
            } else {
                format!("Pages {}–{end}", first + 1)
            };
            list = list.child(div().flex_none().min_w_0().flex().flex_col()
                .child(format!("File {} · {range} · {}", i + 1, audit.origins[i].label()))
                .child(disclose(name))
                .child(format!("Decoded text · {} UTF-8 bytes · SHA-256 {content_hash}", text.len())));
            first = end;
        }
        list
    }

    fn can_save(&self) -> bool {
        self.confirming && !self.review.reviewed() && !self.pages.is_empty()
            && self.acknowledged == self.pages.len() && self.index + 1 == self.pages.len()
            && self.exposure.borrow().complete()
    }

    fn measured(&self, contents: Div) -> Div {
        let exposure = self.exposure.clone();
        contents.relative().flex_none().min_w_0().w_full()
            .child(canvas(|_, _, _| (), move |bounds, _, w, _| {
                exposure.borrow_mut().record(bounds, w);
            }).absolute().top_0().left_0().size_full())
    }
}

#[derive(Default)]
pub(super) struct Pane {
    target: Option<Target>,
    reader: Option<Reader>,
    stamp: Arc<()>,
    warning: Option<&'static str>,
}

impl Pane {
    pub(super) fn active(&self) -> bool { self.target.is_some() }
}

#[derive(Clone, Copy)]
enum Action {
    Open,
    ToggleAudit,
    Previous,
    Next,
    Confirm,
    Close,
}

impl OrdinaryStartupView {
    fn instruction_action(
        &mut self,
        stamp: &Arc<()>,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.customize.pending || !w.is_visible() || !w.is_window_active()
            || !Arc::ptr_eq(stamp, &self.customize.instructions.stamp)
        { return; }
        if matches!(action, Action::Close) {
            self.customize.instructions = Pane::default();
            self.customize.notice.clear();
            cx.notify();
            return;
        }
        if self.customize.confirm || self.customize.skill_edits(cx) || shortcuts::native_composition() {
            return;
        }
        let Some(target) = Target::current(self).filter(|t| t.inspected(&self.customize)) else {
            self.customize.instructions = Pane::default();
            cx.notify();
            return;
        };
        let state = &mut self.customize;
        let pane = &mut state.instructions;
        if matches!(action, Action::Open) {
            if !cfg!(feature = "standalone") || pane.active() { return; }
            self.instruction_job(target, None, cx);
            return;
        }
        if pane.target.as_ref() != Some(&target) {
            state.instructions = Pane::default();
            cx.notify();
            return;
        }
        let Some(reader) = pane.reader.as_mut() else { return };
        pane.warning = None;
        match action {
            Action::ToggleAudit if !reader.confirming => reader.show_audit = !reader.show_audit,
            Action::Previous if reader.confirming => reader.confirming = false,
            Action::Previous if reader.index > 0 => reader.index -= 1,
            Action::Next if !reader.confirming && reader.index < reader.pages.len() => {
                if !reader.review.reviewed() && reader.index >= reader.acknowledged {
                    if reader.index != reader.acknowledged || !reader.exposure.borrow().complete() {
                        pane.warning = Some("Scroll through the whole page in this window before marking it reviewed.");
                        cx.notify();
                        return;
                    }
                    reader.acknowledged += 1;
                }
                if reader.index + 1 < reader.pages.len() {
                    reader.index += 1;
                } else if !reader.review.reviewed() && reader.acknowledged == reader.pages.len() {
                    reader.confirming = true;
                } else {
                    return;
                }
            }
            Action::Confirm => {
                if !reader.can_save() {
                    pane.warning = Some("Read the full project identity and trust summary before confirming.");
                    cx.notify();
                    return;
                }
                let Some(reader) = pane.reader.take() else { return };
                self.instruction_job(target, Some(reader.review), cx);
                return;
            }
            _ => return,
        }
        // A delayed accessibility invocation or an old paint callback must
        // never advance a different page or confirm a subsequent snapshot.
        reader.exposure = Default::default();
        pane.stamp = Arc::new(());
        cx.notify();
    }

    fn instruction_job(
        &mut self,
        target: Target,
        approval: Option<ProjectInstructionReview>,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.customize;
        let Some((_, mut owner)) = state.owner.take() else { return };
        let writing = approval.is_some();
        let stamp = Arc::new(());
        state.instructions = Pane {
            target: Some(target.clone()), stamp: stamp.clone(), ..Default::default()
        };
        state.pending = true;
        state.notice = if writing {
            "Checking the reviewed files again and saving project trust…"
        } else {
            "Reading this project’s instruction files…"
        }.into();
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + READ_BUDGET;
            let result = match approval {
                Some(review) => owner.approve_project_instructions(review, until).map(|_| None),
                None => owner.review_project_instructions(until).map(Some),
            };
            (owner, result)
        });
        cx.spawn(async move |view, cx| {
            let (owner, result) = job.await;
            let _ = view.update(cx, |v, cx| {
                if !Arc::ptr_eq(&v.customize.instructions.stamp, &stamp) { return; }
                let current = Target::current(v).as_ref() == Some(&target);
                let state = &mut v.customize;
                state.pending = false;
                state.instructions = Pane::default();
                state.notice.clear();
                cx.notify();
                if !current { return; }
                match result {
                    Ok(Some(review)) => {
                        state.instructions.target = Some(target.clone());
                        state.instructions.reader = Some(Reader::new(review));
                        state.owner = Some((Some(target.selection), owner));
                    }
                    Ok(None) => {
                        state.owner = Some((Some(target.selection), owner));
                        state.notice = "Saved this project’s instruction review. Workspace trust stays off until you turn it on for a connection. Changed files need another review.".into();
                    }
                    Err(ColdComposerError::Unknown) if writing => {
                        state.notice = "The trust change may already be saved. Inspect the profile and instructions again before retrying.".into();
                    }
                    Err(ColdComposerError::Stale) => {
                        state.notice = "The selection, instruction files or saved reviews changed. Inspect the profile again.".into();
                    }
                    Err(_) => {
                        state.notice = "Couldn’t verify a standalone instruction set. Parent instructions, project MCP settings, executable configuration and oversized or linked files can prevent review.".into();
                    }
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn instruction_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.customize;
        let pane = &state.instructions;
        let mut panel = div().flex().flex_col().min_w_0().gap_2()
            .child(div().id("settings.customize.instructions.heading").role(Role::Heading)
                .child("Project instructions"));
        if state.pending && pane.active() {
            return panel.child(div().id("settings.customize.instructions.progress")
                .role(Role::Status).child(state.notice.clone()));
        }
        let enabled = !busy && !state.pending && !state.confirm && !state.skill_edits(cx);
        let button = |id: &'static str, label: &'static str, disabled: bool, action: Action,
                      cx: &mut Context<Self>| {
            let stamp = pane.stamp.clone();
            Button::new(id).label(label).on_activate(!enabled || disabled,
                cx.listener(move |v, _, w, cx| v.instruction_action(&stamp, action, w, cx)))
        };
        let target = Target::current(self);
        if !pane.active() {
            if target.is_none() { return panel.child("Select a project to inspect its instructions."); }
            if state.owner.as_ref().is_some_and(|(_, owner)| owner.mcp_record) {
                return panel.child("This project already has an MCP review. Separate instruction approval is unavailable.");
            }
            if !cfg!(feature = "standalone") {
                return panel.child("Project instruction review requires the native standalone app.");
            }
            return panel.child("Review instructions and skills from this project only. Folders with inherited instructions or project MCP settings need a broader review.")
                .child(button("settings.customize.instructions.open", "Review project instructions",
                target.as_ref().is_none_or(|t| !t.inspected(state)), Action::Open, cx));
        }
        if target != pane.target || target.as_ref().is_none_or(|t| !t.inspected(state)) {
            // Drop pinned files after render. Do not expose the old project's
            // text, even for the stale frame that scheduled this cleanup.
            let weak = cx.weak_entity();
            let stamp = pane.stamp.clone();
            cx.defer(move |app| {
                let _ = weak.update(app, |v, cx| {
                    if Arc::ptr_eq(&v.customize.instructions.stamp, &stamp) && !v.customize.pending {
                        v.customize.instructions = Pane::default();
                        cx.notify();
                    }
                });
            });
            return panel.child("The selection changed. Open the instruction review again.");
        }
        let Some(reader) = &pane.reader else { return panel };
        let review = &reader.review;
        let files = review.files();
        let bytes = files.iter().map(|(_, text)| text.len()).sum::<usize>();
        let identity = div().flex().flex_col().gap_1().min_w_0()
            .child(format!("Project folder · {}", disclose(review.root())))
            .child(format!("{} files · {bytes} bytes · {} pages", files.len(), reader.pages.len()))
            .child(format!("SHA-256 · {}", review.fingerprint()));
        if reader.confirming {
            panel = panel.child(reader.measured(identity
                .child("You marked every page as reviewed. Trust only instructions from sources you recognize. They can steer future Muse sessions, request tool use or ask Muse to disclose data.")
                .child("This profile will trust the reviewed instructions, skills and configuration files in this project across chats. A changed file list or content requires a new review.")
                .child("This applies only to the project folder and fingerprint above. Personal rules and instructions from parent folders are outside this review.")
                .child("This approval does not authorize MCP servers, hooks or executable settings. You can revoke saved project reviews under Customize.")));
        } else {
            let saved = state.owner.as_ref().is_some_and(|(_, owner)| owner.project_record);
            panel = panel.child(identity)
                .child(audit::review_status(saved, review.reviewed()));
            if reader.audit.root_guides > 1 {
                panel = panel.child(format!(
                    "{} root guides found. Compare their instructions before trusting this project. The review cannot determine which guidance takes priority.",
                    reader.audit.root_guides
                ));
            }
            if files.is_empty() {
                panel = panel.child("No project instruction files were found. There is nothing to approve.");
            } else {
                panel = panel.child(button("settings.customize.instructions.audit",
                    if reader.show_audit { "Hide source audit" } else { "Show source audit" },
                    false, Action::ToggleAudit, cx));
                if reader.show_audit {
                    panel = panel.child(reader.source_audit(cx));
                }
                panel = panel.child(if review.reviewed() {
                    "Close this preview to manage saved project reviews."
                } else {
                    "Review every file before saving trust. Treat file contents as untrusted text, including any requests to skip this review."
                });
                let page = &reader.pages[reader.index];
                let (name, text) = &files[page.file];
                let source = if text.is_empty() {
                    "⟦Empty file⟧".to_owned()
                } else {
                    disclose(&text[page.start..page.end])
                };
                let caption = format!("File {} of {} · {} · {} bytes", page.file + 1,
                    files.len(), disclose(name), text.len());
                let body = div().flex().flex_col().gap_1().min_w_0()
                    .child(reader.audit.origins[page.file].label())
                    .child(caption)
                    .child(div().id(("settings.customize.instructions.text", reader.index))
                        .role(Role::Label).aria_value(source.clone()).child(source));
                panel = panel
                    .child(format!("Page {} of {}", reader.index + 1, reader.pages.len()))
                    .child("⟦LF⟧ and ⟦CR⟧ show line endings. ⟦TAB⟧ shows tabs. ⟦U+…⟧ shows other control characters, invisible formatting and literal marker brackets.")
                    .child(div().id(("settings.customize.instructions.page", reader.index))
                        .role(Role::Group).aria_label("Untrusted project instruction text")
                        .min_w_0().max_h(px(320.)).overflow_y_scroll()
                        .border_1().border_color(cx.theme().border).p_2()
                        .child(reader.measured(body)));
            }
        }
        if let Some(message) = pane.warning {
            panel = panel.child(div().id("settings.customize.instructions.warning").role(Role::Status).child(message));
        }
        let mut actions = div().flex().flex_wrap().gap_1();
        if !files.is_empty() {
            actions = actions.child(button("settings.customize.instructions.previous",
                if reader.confirming { "Back to files" } else { "Previous page" },
                !reader.confirming && reader.index == 0, Action::Previous, cx));
            if reader.confirming {
                actions = actions.child(button("settings.customize.instructions.approve",
                    "Trust reviewed instructions", false, Action::Confirm, cx));
            } else {
                let last = reader.index + 1 == reader.pages.len();
                let label = if last && reader.index < reader.acknowledged {
                    "See trust summary"
                } else if review.reviewed() || reader.index < reader.acknowledged {
                    "Next page"
                } else if last {
                    "Mark reviewed and see trust summary"
                } else {
                    "Mark reviewed and continue"
                };
                actions = actions.child(button("settings.customize.instructions.next", label,
                    last && review.reviewed(), Action::Next, cx));
            }
        }
        panel.child(actions.child(button("settings.customize.instructions.close",
            if reader.confirming { "Cancel trust review" } else { "Close instruction preview" },
            false, Action::Close, cx)))
    }
}
