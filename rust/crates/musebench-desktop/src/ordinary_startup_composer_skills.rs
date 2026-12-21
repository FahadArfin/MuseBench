//! The browser holds an inspected catalog for one saved chat. It cannot
//! start a turn, receive a file path as a skill body or opt into trust.
use super::*;
use gpui_kit::component::input::{Input, InputState};
use musebench_platform::ordinary_profile::{SavedCustomize, SavedSkills};

#[path = "ordinary_startup_skill_inventory.rs"]
mod inventory;
#[path = "ordinary_startup_skill_browser.rs"]
mod browser;

struct Catalog {
    owner: Selection,
    generation: String,
    revision: u64,
    source: Option<SavedCustomize>,
    data: SavedSkills,
    search: Vec<String>,
}

struct Review {
    owner: Selection,
    original: String,
    draft: String,
    mode: String,
    query: String,
    index: usize,
    details: bool,
}

fn featured(name: &str) -> Option<&'static str> {
    Some(match name {
        "plan" => "Plan",
        "grill" => "Challenge requirements",
        "browser-app-delivery" => "Build frontend",
        "visual-coding" => "Refine UI",
        "git" => "Git workflow",
        "create-skill" => "Create skill",
        "workflow-authoring" => "Author workflow",
        "blender" => "Blender",
        _ => return None,
    })
}

pub(in super::super) struct Skills {
    catalog: Option<Catalog>,
    serial: u64,
    pending: bool,
    review: Option<Review>,
    query: Entity<InputState>,
    _watch: Subscription,
    _keys: Subscription,
}

impl Skills {
    pub(in super::super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| InputState::new(w, cx).placeholder("Find a skill by name, source or description")
            .validate(|s, _| s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)));
        let watch = cx.subscribe_in(&query, w, |view, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                if let Some(review) = view.composer.skills.review.as_mut() {
                    if review.query != text {
                        review.query = text;
                        review.index = 0;
                        review.details = false;
                        cx.notify();
                    }
                }
            }
        });
        let target = cx.weak_entity();
        let focus = query.read(cx).focus_handle(cx);
        let keys = cx.intercept_keystrokes(move |event, w, cx| {
            if event.input_preference == InputPreference::KeyBindings && focus.is_focused(w) {
                let _ = target.update(cx, |v, cx| {
                    if v.skill_key(&event.keystroke, w, cx) {
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                });
            }
        });
        Self { catalog: None, serial: 0, review: None, pending: false, query, _watch: watch, _keys: keys }
    }

    pub(in super::super) fn clear(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        self.review = None;
        self.catalog = None;
        self.pending = false;
    }

    pub(in super::super) fn edited(&mut self, value: &str) {
        if self.review.as_ref().is_some_and(|r| r.original != value) { self.review = None; }
    }

    pub(in super::super) fn open(&self) -> bool { self.review.is_some() }
    pub(in super::super) fn pending(&self) -> bool { self.pending }
    pub(in super::super) fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.open() && self.query.update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
    }
}

impl Catalog {
    fn new(owner: Selection, generation: String, revision: u64, source: SavedCustomize, data: SavedSkills) -> Self {
        let search = data.rows.iter().map(|r|
            format!("{} {} {} {} {}", r.id, r.name, r.title, r.scope, r.description).to_lowercase()
        ).collect();
        Self { owner, generation, revision, source: Some(source), data, search }
    }

    fn matches(&self, query: &str, available_only: bool) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let mut rows = self.search.iter().enumerate()
            .filter(|(i, text)| (!available_only || self.data.rows[*i].unavailable_reason.is_none())
                && (query.is_empty() || text.contains(&query)))
            .map(|(i, _)| i).collect::<Vec<_>>();
        rows.sort_by_key(|&i| {
            let row = &self.data.rows[i];
            let featured = featured(&row.name).is_some();
            (!row.id.eq_ignore_ascii_case(&query), !row.name.eq_ignore_ascii_case(&query),
                row.unavailable_reason.is_some(), !featured)
        });
        rows
    }
}

impl OrdinaryStartupView {
    fn skill_catalog(&self) -> Option<&Catalog> {
        let data = self.composer.skills.catalog.as_ref()?;
        (self.composer.bound.as_ref() == Some(&data.owner) && self.selected.as_ref() == Some(&data.owner)
            && self.saved.sidebar.active == self.selected && data.generation == self.saved.generation
            && data.source.is_some()).then_some(data)
    }

    pub(super) fn exact_skill(&self, query: &str) -> Option<Choice> {
        let data = self.skill_catalog()?;
        let name = query.strip_prefix("skill:").unwrap_or(query);
        if name.is_empty() { return None; }
        let mut exact = data.data.rows.iter().enumerate().filter(|(_, r)| r.unavailable_reason.is_none()
            && (r.id.eq_ignore_ascii_case(name) || r.name.eq_ignore_ascii_case(name)));
        let (index, _) = exact.next()?;
        exact.next().is_none().then_some(Choice::Skill { index, revision: data.revision })
    }

    pub(super) fn command_choices(&self, line: &Line<'_>) -> Option<Vec<Choice>> {
        let menu = &self.composer.commands;
        let mut choices: Vec<_> = menu.rows(line)?.into_iter().map(Choice::Command).collect();
        if menu.page != Page::Commands { return Some(choices); }
        if let Some(data) = self.skill_catalog() {
            let name = line.name.strip_prefix("skill:").unwrap_or(&line.name);
            let start = if line.name.is_empty() { choices.len().min(13) }
                else if catalog::exact(&line.name).is_some() { 1 } else { 0 };
            choices.splice(start..start, data.matches(name, true).into_iter()
                .map(|index| Choice::Skill { index, revision: data.revision }));
        }
        if choices.is_empty() && line.name.starts_with("skill:") {
            choices.push(Choice::Command(catalog::exact("skills")?));
        }
        Some(choices)
    }

    pub(super) fn skill_label(&self, i: usize) -> Option<String> {
        let row = self.skill_catalog()?.data.rows.get(i)?;
        let name = if row.name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_:./-".contains(&b)) {
            &row.name
        } else { &row.id };
        Some(format!("/skill:{name:.26} · {:.30} · {:.14}", row.title, row.scope))
    }

    fn skill_action_current(&self, serial: u64, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let skills = &self.composer.skills;
        skills.serial == serial && skills.review.as_ref().is_some_and(|r|
            self.cli_target().as_ref() == Some(&r.owner) && self.composer.mode == r.mode
            && self.composer.input.read(cx).value().as_ref() == r.original.as_str()
            && skills.query.read(cx).value().as_ref() == r.query.as_str())
            && self.accepts_command(w, cx)
            && !skills.query.update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
    }

    pub(in super::super) fn toggle_skill_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.composer.skills.open() {
            self.dismiss_skills(w, cx);
        } else {
            let text = self.composer.input.read(cx).value().to_string();
            let line = catalog::last_line(&text).filter(|l| l.name == "skills" || l.name.is_empty());
            self.show_skill_picker(line, None, w, cx);
        }
    }

    pub(super) fn show_skill_picker(&mut self, line: Option<Line<'_>>, choice: Option<Choice>,
        w: &mut Window, cx: &mut Context<Self>) {
        if !self.accepts_command(w, cx) || self.composer.commands.waiting() { return; }
        let Some(owner) = self.cli_target() else {
            self.command_notice("Open a Muse chat to choose an installed skill.", cx);
            return;
        };
        let original = self.composer.input.read(cx).value().to_string();
        let filter = line.as_ref().and_then(|l| l.name.strip_prefix("skill:"))
            .filter(|name| name.len() <= 200).unwrap_or_default().to_owned();
        let draft = match line {
            Some(l) if l.prefix.is_empty() => l.original_args.to_owned(),
            Some(l) if l.original_args.is_empty() => l.prefix.to_owned(),
            Some(l) => format!("{}\n{}", l.prefix, l.original_args),
            None => original.clone(),
        };
        let (query, details) = if let Some(Choice::Skill { index, revision }) = choice {
            let Some(data) = self.skill_catalog().filter(|s| s.revision == revision) else { return };
            let Some(row) = data.data.rows.get(index).filter(|s| s.unavailable_reason.is_none()) else { return };
            (row.id.clone(), true)
        } else { (filter, false) };
        let index = self.skill_catalog().and_then(|s| s.matches(&query, false).iter()
            .position(|&i| s.data.rows[i].id == query)).unwrap_or_default();
        self.composer.commands = Menu { page: Page::Dismissed, ..Menu::default() };
        self.composer.status.clear();
        let skills = &mut self.composer.skills;
        skills.serial = skills.serial.wrapping_add(1);
        skills.review = Some(Review { owner, original, draft, mode: self.composer.mode.clone(),
            query: query.clone(), index, details });
        skills.query.update(cx, |input, cx| {
            input.set_value(query, w, cx);
            input.focus(w, cx);
        });
        cx.notify();
    }

    fn dismiss_skills(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.skill_action_current(self.composer.skills.serial, w, cx) { return; }
        self.composer.skills.review = None;
        self.composer.status.clear();
        self.command_page(Page::Dismissed, w, cx);
    }

    fn manage_skills(&mut self, serial: u64, w: &mut Window, cx: &mut Context<Self>) {
        if !self.skill_action_current(serial, w, cx) { return; }
        let Some(review) = self.composer.skills.review.take() else { return };
        self.prepare_command("customize", Line { name: "customize".into(), args: String::new(),
            prefix: &review.draft, original_args: "", last: true, source_line: 0..=0 }, w, cx);
    }
}
