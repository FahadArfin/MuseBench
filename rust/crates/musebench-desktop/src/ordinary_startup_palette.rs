//! Session-only launcher. Commands share the existing navigation and shortcut guards.
//! Up/Down wrap and Page Up/Down move eight results while the query owns focus;
//! Home/End remain editor caret keys. Empty searches can be cleared explicitly.
//! Profile migration and rollback remain in the native profile chooser and are
//! intentionally not presented as actions within an already-open workspace.
use super::*;
use gpui_kit::{Animation, AnimationExt};
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    Icon, Selectable,
};

pub(super) struct Palette {
    query: Entity<InputState>,
    selected: usize,
    scroll: ScrollHandle,
    row_anchors: std::cell::RefCell<Vec<ScrollAnchor>>,
    notice: Option<&'static str>,
    previous: Option<WeakFocusHandle>,
    section: Section,
    owner: Option<Selection>,
    generation: String,
    _watch: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Go(Section),
    PreviewCsv,
    Snooze(bool),
    Shortcut(&'static str),
    ReviewChatZip,
    ReviewChatShare,
    ReviewChatDataset,
    ReviewQueue,
    InspectWorktrees,
    ReviewProjectChecks,
    ReviewCheckOutputs,
    ProjectOverview,
    RunOptions,
    EditGoal,
    ProfileActivity,
    ReviewCheckpoints,
    ReviewProjectLessons,
    ImportWorkProject,
}

impl Action {
    fn palette_icon(self) -> ShellIcon {
        match self {
            Self::PreviewCsv | Self::Go(Section::Finance) => ShellIcon::ChartNoAxesCombined,
            Self::ReviewChatZip | Self::ReviewChatShare | Self::ReviewChatDataset
                | Self::ReviewQueue | Self::ReviewCheckpoints | Self::Shortcut(_) => ShellIcon::MessageSquare,
            Self::InspectWorktrees | Self::ProjectOverview | Self::Go(Section::Projects) => ShellIcon::Folder,
            Self::ReviewProjectChecks | Self::ReviewCheckOutputs => ShellIcon::Terminal,
            Self::RunOptions | Self::Go(Section::Appearance) => ShellIcon::SlidersHorizontal,
            Self::EditGoal | Self::ReviewProjectLessons | Self::ImportWorkProject => ShellIcon::PencilLine,
            Self::ProfileActivity => ShellIcon::UserRound,
            Self::Snooze(_) => ShellIcon::Clock3,
            Self::Go(Section::Code) | Self::Go(Section::Home) => ShellIcon::CodeXml,
            Self::Go(Section::Work) => ShellIcon::BriefcaseBusiness,
            Self::Go(Section::Sites) => ShellIcon::Globe,
            Self::Go(Section::Spaces) => ShellIcon::Layers,
            Self::Go(Section::Workflows) => ShellIcon::Workflow,
            Self::Go(Section::Personal) | Self::Go(Section::Imports) => ShellIcon::NotebookPen,
            _ => ShellIcon::Search,
        }
    }

    fn search_aliases(self) -> &'static str {
        match self {
            Self::PreviewCsv => "finance paste csv rows offline temporary",
            Self::ReviewChatShare => "share sharing redact redaction privacy filtered markdown transcript",
            Self::ReviewChatDataset => "dataset jsonl pairs export history curation",
            Self::ReviewQueue => "queue prompts context handoff transfer paused",
            Self::InspectWorktrees => "worktree worktrees git checkout branches dirty status",
            Self::ReviewProjectChecks => "checks diagnostics validation managed terminal command scripts node",
            Self::ReviewCheckOutputs => "terminal output checks history diagnostics logs",
            Self::ProjectOverview => "project details files overview workspace",
            Self::RunOptions => "model reasoning runtime settings options",
            Self::EditGoal => "objective task goal edit",
            Self::ProfileActivity => "activity profile usage history",
            Self::Go(Section::Work) => "saved creative documents library designs slides",
            Self::Go(Section::Sites) => "websites site editor preview",
            Self::Go(Section::Spaces) => "spaces archive recovery",
            Self::Go(Section::Appearance) => "preferences settings data privacy",
            Self::Go(Section::Imports) => "imported archive conversations",
            Self::ReviewCheckpoints => "checkpoints restore interruption recovery before history",
            Self::ReviewProjectLessons => "lessons memory guidance project saved source messages review",
            Self::Shortcut("ctrl-k") => "find and organize chats",
            Self::Shortcut("ctrl-r") => "saved earlier history prompts recall",
            _ => "",
        }
    }

    fn new_review(self) -> bool {
        matches!(self, Self::PreviewCsv | Self::ReviewChatShare | Self::ReviewChatDataset | Self::ReviewQueue
            | Self::InspectWorktrees | Self::ReviewProjectChecks | Self::ReviewCheckOutputs
            | Self::ProjectOverview | Self::RunOptions | Self::EditGoal | Self::ProfileActivity | Self::ReviewCheckpoints | Self::ReviewProjectLessons)
    }
}

#[derive(Clone, Copy)]
struct Command(&'static str, Action);

// The action set is finite. Store only invocation counts in this window,
// never search terms, command arguments, or profile contents.
#[derive(Default)]
pub(super) struct Usage(Vec<(Action,u32)>);

impl Usage {
    fn record(&mut self, action: Action) {
        if let Some((_,count))=self.0.iter_mut().find(|(id,_)| *id==action) {
            *count=count.saturating_add(1);
        } else {
            self.0.push((action,1));
        }
    }

    fn rank(&self, rows:&mut [Command], query:&str) {
        let query=query.trim().to_lowercase();
        rows.sort_by_key(|Command(label,action)| {
            let title=label.split("   ").next().unwrap_or(label).to_lowercase();
            let relevance=if query.is_empty() || title==query {0}
                else if title.starts_with(&query) {1}
                else if title.contains(&query) {2}
                else {3};
            let uses=self.0.iter().find(|(id,_)|id==action).map_or(0,|(_,count)|*count);
            let default=match action {
                Action::Shortcut("ctrl-n")=>0,
                Action::Shortcut("ctrl-k")=>1,
                Action::Shortcut("ctrl-f")=>2,
                Action::ProjectOverview=>3,
                Action::Go(Section::Projects)=>4,
                Action::Go(Section::Appearance)=>5,
                Action::Go(Section::Work | Section::Code | Section::Personal)=>6,
                Action::RunOptions | Action::Shortcut(_)=>7,
                Action::PreviewCsv=>10,
                _=>8,
            };
            (relevance,std::cmp::Reverse(uses),default)
        });
    }
}

fn matches_query(label: &str, query: &str) -> bool {
    let label = label.to_lowercase();
    query
        .split_whitespace()
        .all(|word| label.contains(&word.to_lowercase()))
}

const PALETTE_PAGE: usize = 8;
fn palette_page_row(index: usize, count: usize, reverse: bool) -> Option<usize> {
    if count == 0 { return None; }
    let index = index.min(count - 1);
    Some(if reverse { index.saturating_sub(PALETTE_PAGE) } else { index.saturating_add(PALETTE_PAGE).min(count - 1) })
}

fn next_palette_row(index: usize, count: usize, reverse: bool) -> usize {
    debug_assert!(count > 0 && index < count);
    if reverse { (index + count - 1) % count } else { (index + 1) % count }
}

impl OrdinaryStartupView {
    pub(super) fn palette_available(&self, cx: &App) -> bool {
        !self.busy()
            && !self.opening
            && !self.closing
            && self.section != Section::Personal
            && !self.private_workspace_visible(cx)
            && !self.composer.reviewing_close()
            && !self.composer_review_open()
            && !self.navigation.reviewing_navigation()
            && !self.chat_library.is_open()
            && !self.organizing()
            && !self.chat_find_open()
    }

    fn palette_rows(&self, cx: &App) -> Vec<Command> {
        let Some(palette) = &self.palette else {
            return Vec::new();
        };
        if self.section != palette.section || self.selected != palette.owner
            || self.saved.generation != palette.generation
        {
            return Vec::new();
        }
        let value = palette.query.read(cx).value();
        let query = value.trim_start().trim_start_matches(['/','>']).trim();
        let mut rows = Vec::new();
        let mut add = |label: &'static str, action: Action| {
            if matches_query(&format!("{label} {}", action.search_aliases()), &query) {
                rows.push(Command(label, action));
            }
        };
        if self.section == Section::Code {
            if self.finance.can_preview_csv() {
                add("Preview CSV without opening a ledger", Action::PreviewCsv);
            }
            add(
                "Search chats   Ctrl+K",
                Action::Shortcut("ctrl-k"),
            );
            if self.selected.is_some() {
                add("New chat   Ctrl+N", Action::Shortcut("ctrl-n"));
            }
            if self.selected == self.saved.sidebar.active
                && self.selected.as_ref().is_some_and(|s| s.task_id.is_some())
            {
                add("Search this chat   Ctrl+F", Action::Shortcut("ctrl-f"));
                add("Recall a prompt   Ctrl+R", Action::Shortcut("ctrl-r"));
                add("Open run options", Action::RunOptions);
                add("Review chat goal", Action::EditGoal);
                add("Review portable chat ZIP export", Action::ReviewChatZip);
                add("Review chat sharing · Filtered Markdown", Action::ReviewChatShare);
                add("Review chat dataset · JSONL pairs", Action::ReviewChatDataset);
                add("Review saved prompt queue · Context handoff", Action::ReviewQueue);
                if self.palette_checkpoints_available() {
                    add("Review saved checkpoints · Restore history", Action::ReviewCheckpoints);
                }
            }
            if self.selected.is_some() && self.selected == self.saved.sidebar.active {
                add("Open selected project overview", Action::ProjectOverview);
                add("Review project lessons", Action::ReviewProjectLessons);
                if !self.navigation.outcome_unknown() {
                    add("Inspect managed Git worktrees", Action::InspectWorktrees);
                    add("Review project checks · Managed terminal", Action::ReviewProjectChecks);
                    add("Inspect saved check outputs", Action::ReviewCheckOutputs);
                }
            }
            if self.can_toggle_chat_focus() {
                add(self.chat_focus_label(), Action::Shortcut("ctrl-shift-f"));
            }
        }
        if self.section != Section::Profile {
            add("Open profile activity", Action::ProfileActivity);
        }
        if self.section != Section::Workflows {
            add("Open workflows", Action::Go(Section::Workflows));
        }
        if self.section == Section::Work && self.work.palette_import_available() {
            add("Import Work project (.musework)", Action::ImportWorkProject);
        }
        for (section, label) in [
            (Section::Code, "Code workspace"),
            (Section::Home, "Code home   Alt+Home"),
            (Section::Projects, "Browse projects"),
            (Section::Imports, "Import chat history · Imported chats"),
            (Section::Appearance, "Settings   Ctrl+,"),
            (Section::Work, "Work library"),
            (Section::Finance, "Finance"),
            (Section::Sites, "Sites"),
            (Section::Spaces, "Spaces"),
            (Section::Personal, "Personal"),
        ] {
            if self.section != section {
                add(label, Action::Go(section));
            }
        }
        if let Some((label, pause)) = self.completion_snooze_action() {
            add(label, Action::Snooze(pause));
        }
        self.palette_usage.rank(&mut rows,query);
        rows
    }

    pub(super) fn palette_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("ordinary.palette.open")
            .ghost().icon(ShellIcon::Command)
            .accessibility_label("Commands (Ctrl+P)").tooltip("Search commands · Ctrl+P")
            .on_activate(
                !self.palette_available(cx),
                cx.listener(|view, _, w, cx| {
                    view.open_palette(w, cx);
                }),
            )
    }

    pub(super) fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.palette.is_some() || !self.palette_available(cx)
            || native_composition()
            || self.composer.composing(w, cx)
            || self.prompt_queue.composing(w, cx)
        {
            return false;
        }
        let previous = w.focused(cx).as_ref().map(FocusHandle::downgrade);
        let query = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Search commands")
                .validate(|text, _| text.len() <= 256)
        });
        let watch = cx.subscribe_in(&query, w, |view, field, event, _, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            if let Some(palette) = &mut view.palette {
                if palette.query.entity_id() != field.entity_id() { return; }
                palette.selected = 0;
                palette.notice = None;
                cx.notify();
            }
        });
        query.update(cx, |input, cx| input.focus(w, cx));
        self.palette = Some(Palette {
            query,
            previous,
            selected: 0,
            scroll: ScrollHandle::new(),
            row_anchors: Default::default(),
            notice: None,
            section: self.section,
            owner: self.selected.clone(),
            generation: self.saved.generation.clone(),
            _watch: watch,
        });
        cx.notify();
        true
    }

    pub(super) fn dismiss_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.take() {
            if self.section == palette.section && self.selected == palette.owner
                && self.saved.generation == palette.generation
            {
                if let Some(previous) = palette.previous.and_then(|handle| handle.upgrade()) {
                    previous.focus(w, cx);
                }
            }
            cx.notify();
        }
    }

    pub(super) fn palette_composing(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        native_composition()
            || self.palette.as_ref().is_some_and(|palette| {
                palette
                    .query
                    .update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
            })
    }

    fn choose_palette(&mut self, expected: EntityId, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.palette.as_ref().is_none_or(|p| p.query.entity_id() != expected)
            || !self.palette_available(cx)
            || !w.is_visible() || !w.is_window_active()
            || self.palette_composing(w, cx)
            || !self.palette_rows(cx).iter().any(|row| row.1 == action)
        {
            return;
        }
        if action.new_review() && (!w.is_visible() || !w.is_window_active()
            || self.has_full_view() || self.composer.composing(w, cx) || self.prompt_queue.composing(w, cx)
            || self.prompt_queue.dirty(w, cx) || self.composer.needs_review(w, cx)) {
            if let Some(palette) = &mut self.palette {
                palette.notice = Some("Finish the current draft or queue review before opening this command.");
                cx.notify();
            }
            return;
        }
        // Restore the still-current underlying focus first. Commands that open
        // another panel remember this handle, and non-navigating commands keep
        // it instead of leaving focus attached to the removed search field.
        self.palette_usage.record(action);
        self.dismiss_palette(w, cx);
        match action {
            Action::PreviewCsv => self.preview_csv_from_code(w, cx),
            Action::Snooze(pause) => self.set_completion_snooze(pause, cx),
            Action::Go(section) => {
                if self.navigate_local_section(section, w, cx) && section == Section::Appearance {
                    self.keyboard.settings.focus(w, cx);
                }
            }
            Action::Shortcut(binding) => {
                if let Ok(key) = Keystroke::parse(binding) {
                    self.workspace_shortcut(&key, w, cx);
                }
            }
            Action::ReviewChatZip => self.palette_review_chat_zip(w,cx),
            Action::ReviewChatShare => self.palette_review_chat_share(w, cx),
            Action::ReviewChatDataset => self.palette_review_chat_dataset(w, cx),
            Action::ReviewQueue => self.read_workflow_queue(w, cx),
            Action::InspectWorktrees => self.load_managed_worktrees(w, cx),
            Action::ReviewProjectChecks => self.show_workspace_checks(false, w, cx),
            Action::ReviewCheckOutputs => self.show_workspace_checks(true, w, cx),
            Action::ProjectOverview => {
                if let Some(project) = self.selected.as_ref().map(|s| s.project_id.clone()) {
                    self.open_project_overview(project, w, cx);
                }
            }
            Action::RunOptions => self.open_run_options(None, w, cx),
            Action::EditGoal => self.edit_goal(None, w, cx),
            Action::ProfileActivity => {
                if self.navigate_local_section(Section::Profile, w, cx) { self.read_profile_activity(w, cx); }
            }
            Action::ReviewCheckpoints => self.palette_review_checkpoints(w, cx),
            Action::ReviewProjectLessons => self.open_lesson_review(None, w, cx),
            Action::ImportWorkProject => self.palette_import_work_project(w,cx),
        }
    }

    pub(super) fn palette_input_key(
        &mut self,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(palette) = &self.palette else {
            return false;
        };
        if !palette.query.read(cx).focus_handle(cx).is_focused(w) {
            return false;
        }
        if self.palette_composing(w, cx) {
            // A marked query may still be handling candidate navigation.
            return false;
        }
        let rows = self.palette_rows(cx);
        let n = rows.len();
        if n == 0 {
            return true;
        }
        let index = palette.selected.min(n - 1);
        if key.key == "enter" {
            self.choose_palette(palette.query.entity_id(), rows[index].1, w, cx);
        } else if let Some(palette) = &mut self.palette {
            palette.notice = None;
            palette.selected = match key.key.as_str() {
                "up" => next_palette_row(index, n, true),
                "down" => next_palette_row(index, n, false),
                "pageup" => palette_page_row(index, n, true).unwrap_or(index),
                "pagedown" => palette_page_row(index, n, false).unwrap_or(index),
                _ => return false,
            };
            // Keep keyboard selection visible without moving focus out of the
            // query or changing text selection. Anchors belong to this palette.
            if let Some(anchor) = palette.row_anchors.borrow().get(palette.selected) {
                anchor.scroll_to(w, cx);
            }
            cx.notify();
        }
        true
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.palette.as_ref().expect("open palette");
        let rows = self.palette_rows(cx);
        let expected = palette.query.entity_id();
        let selected = palette.selected.min(rows.len().saturating_sub(1));
        let status = palette.notice.map(str::to_owned).unwrap_or_else(|| rows.get(selected).map_or_else(
            || "No matching commands. Clear or change the search to try again.".to_string(),
            |row| {
                format!(
                    "{} of {} · {} · ↑ ↓ choose · Page Up/Down move eight · Enter open · Esc close",
                    selected + 1,
                    rows.len(),
                    row.0
                )
            },
        ));
        let mut panel = div()
            .id("ordinary.palette")
            .role(Role::Group)
            .aria_label("Command palette")
            .w_full()
            .max_w(px(660.))
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(px(16.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .pt_4()
                    .pb_3()
                    .child(
                        div()
                            .flex().items_center().gap_3()
                            .child(div().size(px(36.)).rounded_lg().bg(cx.theme().muted)
                                .flex().items_center().justify_center().text_color(cx.theme().muted_foreground)
                                .child(Icon::new(ShellIcon::Search).size(px(18.))))
                            .child(div().flex().flex_col().gap_1()
                                .child(div().id("ordinary.palette.heading").role(Role::Heading)
                                    .font_weight(FontWeight::SEMIBOLD).text_size(px(16.)).child("Command palette"))
                                .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                                    .child("Type a command or shortcut"))),
                    )
                    .child(
                        Button::new("ordinary.palette.close")
                            .ghost().icon(ShellIcon::X)
                            .accessibility_label("Close palette").tooltip("Close · Esc")
                            .on_activate(
                                false,
                                cx.listener(move |view, _, w, cx| {
                                    if view.palette.as_ref().is_some_and(|p| p.query.entity_id() == expected) {
                                        view.dismiss_palette(w, cx);
                                    }
                                }),
                            ),
                    ),
            )
            .child(div().px_4().pb_3().child(div().id("ordinary.palette.query.keys").capture_key_down(cx.listener(move |view, event: &KeyDownEvent, w, cx| {
                let key = &event.keystroke;
                if key.modifiers.control || key.modifiers.shift || key.modifiers.alt || key.modifiers.platform
                    || event.prefer_character_input || !matches!(key.key.as_str(), "pageup" | "pagedown")
                    || view.palette_composing(w, cx) { return; }
                if view.palette_input_key(key, w, cx) { w.prevent_default(); cx.stop_propagation(); }
            })).child(Input::new(&palette.query).aria_label("Search commands"))));
        let mut results = div().id("ordinary.palette.results")
            .w_full().max_h(px(440.)).overflow_y_scroll().track_scroll(&palette.scroll)
            .flex().flex_col().gap_1().px_2().py_2()
            .border_t_1().border_color(cx.theme().border);
        if rows.is_empty() {
            let query = palette.query.clone();
            results = results.child(div().px_3().py_3().text_color(cx.theme().muted_foreground)
                .child("No matching commands."));
            results = results.child(Button::new("ordinary.palette.clear").ghost().label("Clear command search")
                .on_activate(false, cx.listener(move |view, _, w, cx| {
                    if view.palette.as_ref().is_none_or(|p| p.query.entity_id() != expected)
                        || view.palette_composing(w, cx) || !w.is_window_active() || !w.is_visible() { return; }
                    query.update(cx, |field, cx| { field.set_value("", w, cx); field.focus(w, cx); });
                })));
        }
        {
            let mut anchors = palette.row_anchors.borrow_mut();
            while anchors.len() < rows.len() {
                anchors.push(ScrollAnchor::for_handle(palette.scroll.clone()));
            }
            anchors.truncate(rows.len());
        }
        for (index, Command(label, action)) in rows.into_iter().enumerate() {
            let anchor = palette.row_anchors.borrow()[index].clone();
            let active = index == selected;
            let (title,keys) = label.split_once("   ").unwrap_or((label,""));
            let icon = Icon::new(action.palette_icon()).text_color(if active {
                cx.theme().accent_foreground
            } else {
                cx.theme().muted_foreground
            });
            results = results.child(
                div().id(("ordinary.palette.anchor", index)).anchor_scroll(Some(anchor))
                    .rounded_md().border_1()
                    .border_color(cx.theme().transparent)
                    .bg(if active { cx.theme().primary.opacity(0.14) } else { cx.theme().transparent })
                    .child(Button::new(("ordinary.palette.row", index))
                    .ghost().w_full().accessibility_label(label)
                    .child(div().flex().w_full().min_w_0().gap_3().items_center()
                        .child(icon.size(px(16.)))
                        .child(div().flex_1().min_w_0().truncate().child(title))
                        .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child(keys)))
                    .selected(active)
                    .on_activate(
                        false,
                        cx.listener(move |view, _, w, cx| view.choose_palette(expected, action, w, cx)),
                    )),
            );
        }
        panel = panel.child(results).child(div().id("ordinary.palette.status")
            .role(Role::Status).aria_label(status)
            .border_t_1().border_color(cx.theme().border).px_4().py_2().text_size(px(12.))
            .text_color(cx.theme().muted_foreground)
            .child(palette.notice.unwrap_or("↑ ↓ Navigate   ·   Enter Open   ·   Esc Close")));
        // The query entity is created on open and stays stable while typing.
        // Its ID gives each opening a fresh animation without restarting on edits.
        let motion = cx.theme().motion.clone();
        let duration = motion.duration_fast.min(std::time::Duration::from_millis(160));
        let panel = if duration.is_zero() || cx.reduce_motion() {
            panel.into_any_element()
        } else {
            let easing = motion.easing_enter;
            panel.relative().with_animation(
                ("ordinary.palette.enter", expected),
                Animation::new(duration).with_easing(move |t| easing.sample(t).clamp(0., 1.)),
                |panel, progress| panel.top(px(-6. * (1. - progress))).opacity(progress),
            ).into_any_element()
        };
        div()
            .id("ordinary.palette.scroll")
            .size_full()
            .overflow_y_scroll()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .text_size(cx.theme().font_size)
            .child(div().w_full().flex().justify_center().items_start().p_4().pt(px(48.)).child(panel))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn command_ranking_prefers_frequent_actions_but_respects_typed_titles() {
        let mut usage=Usage::default();
        let mut rows=vec![Command("Preview CSV", Action::PreviewCsv),Command("New chat",Action::Shortcut("ctrl-n"))];
        usage.rank(&mut rows,"");
        assert_eq!(rows[0].0,"New chat");
        usage.record(Action::PreviewCsv);
        usage.rank(&mut rows,"");
        assert_eq!(rows[0].0,"Preview CSV");
        usage.rank(&mut rows,"new");
        assert_eq!(rows[0].0,"New chat");
    }
    #[::core::prelude::v1::test]
    fn palette_navigation_wraps_at_both_ends() {
        assert_eq!(next_palette_row(0, 4, true), 3);
        assert_eq!(next_palette_row(3, 4, false), 0);
        assert_eq!(next_palette_row(0, 1, false), 0);
    }

    #[::core::prelude::v1::test]
    fn page_navigation_clamps_and_handles_empty_results() {
        assert_eq!(palette_page_row(0, 0, false), None);
        assert_eq!(palette_page_row(2, 20, false), Some(10));
        assert_eq!(palette_page_row(2, 20, true), Some(0));
        assert_eq!(palette_page_row(18, 20, false), Some(19));
        assert_eq!(palette_page_row(99, 3, true), Some(0));
    }

    #[::core::prelude::v1::test]
    fn search_accepts_unordered_terms_and_shortcuts() {
        assert!(matches_query(
            "Search chats   Ctrl+K",
            "CHAT  find"
        ));
        assert!(matches_query("Search this chat   Ctrl+F", "ctrl+f"));
        assert!(matches_query("Settings", "   "));
        assert!(matches_query(Action::PreviewCsv.search_aliases(), "finance csv"));
        assert!(Action::PreviewCsv.new_review());
        assert!(!matches_query("Code home", "code project"));
        assert!(matches_query(Action::ReviewChatShare.search_aliases(), "redact markdown"));
        assert!(matches_query(Action::ReviewChatDataset.search_aliases(), "pairs jsonl"));
        assert!(matches_query(Action::ReviewQueue.search_aliases(), "context transfer"));
        assert!(matches_query(Action::ReviewCheckOutputs.search_aliases(), "terminal logs"));
        assert!(matches_query(Action::Go(Section::Work).search_aliases(), "saved slides"));
        assert!(matches_query(Action::Go(Section::Sites).search_aliases(), "website preview"));
        assert!(matches_query(Action::ProjectOverview.search_aliases(), "project details"));
        assert!(matches_query(Action::ReviewProjectLessons.search_aliases(), "lessons source"));
        assert!(Action::ReviewProjectLessons.new_review());
        assert!(!matches_query(Action::ReviewProjectChecks.search_aliases(), "checkout archive"));
    }
}
