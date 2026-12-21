//! Keyboard and pointer controls share the same local command selection.
use super::*;
use gpui_kit::component::{ActiveTheme, Selectable};

#[path = "ordinary_startup_command_catalog.rs"]
mod catalog;
#[path = "ordinary_startup_command_dispatch.rs"]
mod dispatch;
#[path = "ordinary_startup_composer_skills.rs"]
pub(super) mod skills;
use catalog::{Command, Line};

const PAGE: usize = 4;

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Command(Command),
    Skill { index: usize, revision: u64 },
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Commands,
    Help,
    Themes,
    Dismissed,
}

#[derive(Default)]
pub(super) struct Menu {
    page: Page,
    index: usize,
    moved: bool,
    pending: Option<Pending>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Pending {
    owner: Selection,
    id: &'static str,
    args: String,
    expected: String,
    mode: String,
}

impl Menu {
    fn input<'a>(&self, text: &'a str) -> Option<Line<'a>> {
        let last = catalog::last_line(text);
        if last.is_none() && matches!(self.page, Page::Help | Page::Themes) {
            return catalog::parse(text);
        }
        last
    }

    fn input_at<'a>(&self, text: &'a str, field: &TextareaState) -> Option<Line<'a>> {
        if field.has_multiple_selections() { return None; }
        let selection = field.selected_range();
        self.input(text).filter(|line| selection.is_empty() && line.source_line.contains(&selection.start))
    }

    pub(super) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn edited(&mut self, text: &str) {
        let pending = self.pending.take().filter(|p| p.expected == text);
        *self = Self { pending, ..Self::default() };
    }

    fn rows(&self, line: &Line<'_>) -> Option<Vec<Command>> {
        match self.page {
            Page::Dismissed => None,
            Page::Commands if !line.last => None,
            Page::Commands => Some(catalog::choices(&line.name, false, false)),
            Page::Help => Some(catalog::choices("", true, false)),
            Page::Themes => Some(catalog::choices("", false, true)),
        }
    }
}

impl Composer {
    pub(super) fn has_command(&self, cx: &App) -> bool {
        self.skills.open() || self.commands.pending.is_some() || catalog::parse(&self.input.read(cx).value()).is_some()
    }

    pub(super) fn has_command_text(&self, value:&str) -> bool {
        self.skills.open() || self.commands.pending.is_some() || catalog::parse(value).is_some()
    }
}

impl OrdinaryStartupView {
    fn accepts_command(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.composer_available()
            && !crate::ordinary_startup_view::shortcuts::native_composition()
            && !self.composer.composing(w, cx)
    }

    fn command_notice(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.composer.status = message.into();
        cx.notify();
    }

    fn command_page(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        self.composer.commands = Menu { page, ..Menu::default() };
        if matches!(page, Page::Help | Page::Themes) {
            // Explicitly opening help or themes can follow a submit from
            // elsewhere in the draft. Focus its command line for menu keys.
            let field = self.composer.input.read(cx);
            let value = field.value();
            if self.composer.commands.input_at(&value, field).is_none() {
                if let Some(line) = self.composer.commands.input(&value) {
                    let end = *line.source_line.end();
                    self.composer.input.update(cx, |input, cx| {
                        input.set_selected_range(end..end, cx);
                        w.notify_text_selection_changed(input.presentation().focus_handle());
                    });
                }
            }
        }
        self.composer.input.read(cx).focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    fn move_command(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.composer.commands.index = index;
        self.composer.commands.moved = true;
        self.composer.input.read(cx).focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    pub(super) fn command_key(&mut self, key: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.composer.skills.open() { return self.skill_key(key, w, cx); }
        if (key.modifiers.control && key.key != "enter") || key.modifiers.shift { return false; }
        if self.composer.commands.waiting() {
            if key.key != "escape" || !self.accepts_command(w, cx) { return false; }
            self.cancel_saved_command(w, cx);
            return true;
        }
        let field = self.composer.input.read(cx);
        let value = field.value();
        let menu = &self.composer.commands;
        let Some(line) = menu.input_at(&value, field) else { return false };
        let Some(rows) = self.command_choices(&line) else { return false };
        if !self.accepts_command(w, cx) { return false; }
        let n = rows.len();
        let page = menu.page;
        let index = menu.index.min(n.saturating_sub(1));
        match key.key.as_str() {
            "escape" | "left" if page != Page::Commands => self.command_page(Page::Commands, w, cx),
            "escape" => self.command_page(Page::Dismissed, w, cx),
            "right" if matches!(rows.get(index), Some(Choice::Command(c)) if c.id == "theme") && line.args.is_empty() =>
                self.command_page(Page::Themes, w, cx),
            "right" if matches!(rows.get(index), Some(Choice::Command(c)) if c.id == "skills") =>
                self.show_skill_picker(Some(line), None, w, cx),
            "up" if n > 0 => self.move_command((index + n - 1) % n, w, cx),
            "down" if n > 0 => self.move_command((index + 1) % n, w, cx),
            "home" if n > 0 => self.move_command(0, w, cx),
            "end" if n > 0 => self.move_command(n - 1, w, cx),
            "pageup" if n > 0 => self.move_command(index.saturating_sub(PAGE), w, cx),
            "pagedown" if n > 0 => self.move_command((index + PAGE).min(n - 1), w, cx),
            "enter" | "tab" => {
                // A fuzzy match in the description must not silently replace an
                // unknown command on Enter. Tab or explicit selection confirms it.
                if page == Page::Commands && key.key == "enter" && !menu.moved
                    && !line.name.is_empty() && catalog::exact(&line.name).is_none()
                    && self.exact_skill(&line.name).is_none()
                {
                    if line.name.starts_with("skill:") {
                        self.show_skill_picker(Some(line), None, w, cx);
                        return true;
                    }
                    self.command_notice("Unknown command. Type /help to browse commands. Nothing was sent.", cx);
                    return true;
                }
                if let Some(entry) = rows.get(index) {
                    self.choose_command(*entry, line, w, cx);
                } else {
                    self.command_notice("Unknown command. Type /help to browse commands. Nothing was sent.", cx);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn submit_command(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.composer.skills.open() { return true; }
        if self.composer.commands.pending.is_some() {
            self.command_notice("Choose whether to save and continue, or keep editing the draft.", cx);
            return true;
        }
        let value = self.composer.input.read(cx).value();
        let Some(line) = catalog::parse(&value) else { return false };
        if !self.accepts_command(w, cx) { return true; }
        if line.name.is_empty() {
            self.command_page(Page::Help, w, cx);
        } else if let Some(entry) = catalog::exact(&line.name) {
            self.choose_command(Choice::Command(entry), line, w, cx);
        } else if let Some(entry) = self.exact_skill(&line.name) {
            self.choose_command(entry, line, w, cx);
        } else if line.name.starts_with("skill:") {
            self.show_skill_picker(Some(line), None, w, cx);
        } else {
            self.command_notice("Unknown command. Type /help to browse commands. Nothing was sent.", cx);
        }
        true
    }

    fn choose_command(&mut self, choice: Choice, mut line: Line<'_>, w: &mut Window, cx: &mut Context<Self>) {
        let entry = match choice {
            Choice::Command(c) => c,
            Choice::Skill { .. } => return self.show_skill_picker(Some(line), Some(choice), w, cx),
        };
        match entry.id {
            "skills" => self.show_skill_picker(Some(line), None, w, cx),
            "help" if !line.args.is_empty() => {
                self.command_notice("Use /help on its own or type / followed by part of a command name.", cx);
            }
            "help" => self.command_page(Page::Help, w, cx),
            "theme" if line.args.is_empty() => self.command_page(Page::Themes, w, cx),
            "system" | "dark" | "light" => {
                line.args = entry.id.into();
                self.prepare_command("theme", line, w, cx);
            }
            id => self.prepare_command(id, line, w, cx),
        }
    }

    pub(super) fn command_menu(&self, value:&SharedString, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let field = self.composer.input.read(cx);
        let menu = &self.composer.commands;
        let line = menu.input_at(value, field)?;
        let rows = self.command_choices(&line)?;
        let page = menu.page;
        let owner = self.composer.bound.clone()?;
        let n = rows.len();
        let index = menu.index.min(n.saturating_sub(1));
        let first = index / PAGE * PAGE;
        let title = match page {
            Page::Themes => "Theme",
            Page::Help => "Command help",
            _ => "Slash commands",
        };
        let mut heading = div().flex().items_center().gap_1().flex_wrap()
            .child(if n == 0 { title.into() } else { format!("{title} · {} of {n}", index + 1) });
        let mut panel = div().id("ordinary.composer.commands").absolute().bottom(relative(1.0))
            .left_0().right_0().mb_1().p_2().rounded_md().border_1()
            .bg(cx.theme().background).text_color(cx.theme().foreground).border_color(cx.theme().border)
            .flex().flex_col().gap_1().occlude().role(Role::Group).aria_label(title);
        for (id, label, target) in [
            ("ordinary.command.previous", "Previous", first.checked_sub(PAGE)),
            ("ordinary.command.next", "Next", (first + PAGE < n).then_some(first + PAGE)),
            ("ordinary.command.back", if page == Page::Commands { "Dismiss" } else { "Back" }, None),
        ] {
            if target.is_none() && id != "ordinary.command.back" { continue; }
            let owner = owner.clone();
            let expected = (*value).clone();
            heading = heading.child(Button::new(id).label(label).on_activate(false, cx.listener(move |v, _, w, cx| {
                if v.selected.as_ref() != Some(&owner) || v.composer.commands.page != page
                    || v.composer.input.read(cx).value() != expected || !v.accepts_command(w, cx)
                    || v.composer.commands.input_at(&expected, v.composer.input.read(cx)).is_none() { return; }
                if let Some(i) = target {
                    v.move_command(i, w, cx);
                } else {
                    v.command_page(if page == Page::Commands { Page::Dismissed } else { Page::Commands }, w, cx);
                }
            })));
        }
        panel = panel.child(heading);
        for (i, row) in rows.iter().copied().enumerate().skip(first).take(PAGE) {
            let owner = owner.clone();
            let expected = (*value).clone();
            let label = match row {
                Choice::Command(c) if page == Page::Themes => format!("/theme {}", c.id),
                Choice::Command(c) => format!("/{}  ·  {}", c.id, c.label),
                Choice::Skill { index, .. } => self.skill_label(index)?,
            };
            panel = panel.child(Button::new(("ordinary.command.row", i)).label(label).selected(i == index)
                .on_activate(false, cx.listener(move |v, _, w, cx| {
                    if v.selected.as_ref() != Some(&owner) || v.composer.commands.page != page
                        || v.composer.input.read(cx).value() != expected || !v.accepts_command(w, cx) { return; }
                    if let Some(line) = v.composer.commands.input_at(&expected, v.composer.input.read(cx)) {
                        v.choose_command(row, line, w, cx);
                    }
                })));
        }
        let note = match rows.get(index) {
            Some(Choice::Command(c)) => format!("{} of {n} · {} · {} · ↑ ↓ choose · Enter or Tab select · Esc back", index + 1, c.label, c.hint),
            Some(Choice::Skill { index: skill, .. }) => format!("{} of {n} · {} · Enter or Tab to review · Esc back", index + 1, self.skill_label(*skill)?),
            None => "Unknown command. Type /help for commands or /skills to inspect the catalog.".into(),
        };
        Some(panel.child(div().id("ordinary.command.hint").role(Role::Status)
            .aria_label(note.clone()).child(note)))
    }

    fn same_command(&self, p: &Pending, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.selected.as_ref() == Some(&p.owner) && self.composer.mode == p.mode
            && self.composer.input.read(cx).value().as_ref() == p.expected.as_str()
            && !self.busy() && self.accepts_command(w, cx)
    }

    fn cancel_saved_command(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.command_page(Page::Commands, w, cx);
        self.command_notice("Command cancelled. Your draft is still here.", cx);
    }

    pub(super) fn command_continuation(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.composer.commands.pending.clone()?;
        let cancel = p.clone();
        let dirty = self.composer.changed_mode() || self.composer.baseline != p.expected;
        let label = if dirty { format!("Save draft and continue /{}", p.id) } else { format!("Continue /{}", p.id) };
        Some(div().flex().gap_1().flex_wrap()
            .child(Button::new("ordinary.command.continue").label(label)
                .on_activate(self.busy() || self.composer.mode != p.mode, cx.listener(move |v, _, w, cx| {
                    if v.composer.commands.pending.as_ref() != Some(&p) || !v.same_command(&p, w, cx) { return; }
                    if !v.command_destination_available(p.id, &p.args, cx) { return; }
                    if v.composer.needs_review(w, cx) {
                        v.save_before_command(super::Action::Save, Some(p.clone()), w, cx);
                    } else {
                        v.continue_saved_command(p.clone(), w, cx);
                    }
                })))
            .child(Button::new("ordinary.command.cancel").label("Keep editing")
                .on_activate(false, cx.listener(move |v, _, w, cx| {
                    if v.composer.commands.pending.as_ref() == Some(&cancel) && v.accepts_command(w, cx) {
                        v.cancel_saved_command(w, cx);
                    }
                }))))
    }

    pub(super) fn continue_saved_command(&mut self, p: Pending, w: &mut Window, cx: &mut Context<Self>) {
        if self.composer.commands.pending.as_ref() != Some(&p)
            || !self.same_command(&p, w, cx) || self.composer.needs_review(w, cx) { return; }
        if !self.command_destination_available(p.id, &p.args, cx) { return; }
        self.composer.commands = Menu::default();
        self.dispatch_command(p, w, cx);
    }
}
