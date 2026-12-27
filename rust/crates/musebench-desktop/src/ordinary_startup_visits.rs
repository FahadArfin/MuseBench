//! Session-only navigation. An entry holds identities, never a draft, grant,
//! credential, cached document or action that might be repeated on return.
use gpui_kit::prelude::FluentBuilder as _;
use super::*;
use crate::ordinary_code_view::{sites::SitesControls, spaces::SpacesControls};

#[derive(Clone, PartialEq, Eq)]
enum Visit {
    Code(Option<Selection>),
    Overview(String),
    Work(Option<String>),
    Room(String),
    Site(String),
    Settings,
    Category(&'static str),
    Customize(&'static str),
    Area(Section),
}
#[derive(Default)]
pub(super) struct History {
    entries: Vec<Visit>,
    cursor: usize,
    moving: Option<usize>,
}

impl History {
    fn observe(&mut self, here: Visit) {
        if let Some(index) = self.moving.take() {
            if self.entries.get(index) == Some(&here) {
                self.cursor = index;
                return;
            }
            // A stale or archived destination may fail to reopen. Keep the
            // cursor on the last successful visit and skip that dead entry.
            if self.entries.get(self.cursor) == Some(&here) {
                self.entries.remove(index);
                if index < self.cursor { self.cursor -= 1; }
                return;
            }
        }
        if self.entries.get(self.cursor) == Some(&here) { return; }
        self.entries.truncate(self.cursor + 1);
        self.entries.push(here);
        if self.entries.len() > 100 { self.entries.remove(0); }
        self.cursor = self.entries.len() - 1;
    }
}

impl OrdinaryStartupView {
    fn current_visit(&self) -> Visit {
        match self.section {
            Section::Code => Visit::Code(self.selected.clone()),
            Section::Overview => Visit::Overview(self.overview.project.clone()),
            Section::Work => Visit::Work(self.work.visit_id()),
            Section::Sites => self.sites.as_ref().and_then(|s| s.ui.launch_selection())
                .map(|(id, _, _)| Visit::Site(id)).unwrap_or(Visit::Area(Section::Sites)),
            Section::Spaces => self.spaces.as_ref().and_then(|s| s.ui.search_room()
                .filter(|id| s.ui.can_revisit_room(id))).map(|s| Visit::Room(s.to_owned()))
                .unwrap_or(Visit::Area(Section::Spaces)),
            Section::Appearance => {
                if let Some(tab) = self.selected_customize_tab() { Visit::Customize(tab) }
                else if let Some(category) = self.selected_settings_category() { Visit::Category(category) }
                else { Visit::Settings }
            }
            // These tools carry a chat-specific review. A history entry must
            // return to the chat, never replay an approval or re-arm a tool.
            Section::Goal | Section::Guidance | Section::RunOptions |
            Section::PromptShelf => Visit::Code(self.selected.clone()),
            section => Visit::Area(section),
        }
    }
    pub(super) fn remember_workspace_visit(&mut self) {
        if self.opening || self.closing || self.document_viewer.is_some() { return; }
        let here = self.current_visit();
        self.visits.observe(here);
    }
    fn workspace_destination(&self, forward: bool) -> Option<usize> {
        if self.busy() || self.visits.moving.is_some() || self.has_full_view()
            || self.opening || self.closing || self.navigation.writing
            || self.section == Section::Code && (self.navigation.reviewing_navigation() || self.plan.open() || self.project_preview.active()) {
            return None;
        }
        self.history_candidate(forward)
    }

    fn history_candidate(&self, forward: bool) -> Option<usize> {
        let h = &self.visits;
        let available = |index: &usize| match &h.entries[*index] {
            Visit::Code(None) => self.selected.is_none(),
            Visit::Work(Some(id)) => self.work.can_revisit(id),
            Visit::Site(id) => self.sites.as_ref().is_some_and(|s| s.ui.can_revisit_site(id)),
            Visit::Room(id) => self.spaces.as_ref().is_some_and(|s| s.ui.can_revisit_room(id)),
            Visit::Area(Section::Sites) => self.sites.as_ref().is_none_or(|s| s.ui.launch_selection().is_none()),
            Visit::Area(Section::Spaces) => self.spaces.as_ref().is_none_or(|s| s.ui.search_room().is_none_or(|id| !s.ui.can_revisit_room(id))),
            Visit::Area(Section::Personal) => cfg!(feature = "standalone"),
            _ => true,
        };
        if forward {
            (h.cursor + 1..h.entries.len()).find(available)
        } else {
            (0..h.cursor).rev().find(available)
        }
    }
    pub(super) fn move_workspace_history(
        &mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self.workspace_destination(forward) else { return false; };
        let target = self.visits.entries[index].clone();
        let accepted = match &target {
            Visit::Code(Some(selection)) if self.selected.as_ref() != Some(selection) => {
                let action = match &selection.task_id {
                    Some(task) => navigation::Action::Task(selection.project_id.clone(), task.clone()),
                    None => navigation::Action::Project(selection.project_id.clone()),
                };
                self.navigate_saved(action, w, cx);
                self.navigation.writing
            }
            Visit::Code(_) => self.navigate_local_section(Section::Code, w, cx),
            Visit::Overview(id) => self.open_project_overview(id.clone(), w, cx),
            Visit::Settings => self.settings_overview(w, cx),
            Visit::Category(id) => self.select_settings_category(id, w, cx),
            Visit::Customize(tab) => self.select_customize_tab(tab, w, cx),
            Visit::Work(id) => self.navigate_local_section(Section::Work, w, cx)
                && self.work.revisit(id.as_deref(), cx),
            Visit::Site(id) => self.navigate_local_section(Section::Sites, w, cx)
                && self.revisit_site(id, w, cx),
            Visit::Room(id) => self.navigate_local_section(Section::Spaces, w, cx)
                && self.revisit_room(id, w, cx),
            Visit::Area(Section::Profile) => {
                if !self.navigate_local_section(Section::Profile, w, cx) { return true; }
                self.read_profile_activity(w, cx);
                true
            }
            Visit::Area(section) => self.navigate_local_section(*section, w, cx),
        };
        if accepted {
            // A saved chat or Work document loads asynchronously. Only a
            // successfully rendered destination advances the cursor.
            self.visits.moving = Some(index);
            cx.notify();
        }
        true
    }
    pub(super) fn workspace_history_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut controls = div().id("ordinary.history.navigation")
            .role(Role::Group).aria_label("Navigation history").flex().gap_1();
        for (id, label, forward) in [
            ("ordinary.history.back", "Go back", false),
            ("ordinary.history.forward", "Go forward", true),
        ] {
            controls = controls.child(Button::new(id).ghost().tooltip(label)
                .icon(if forward { ShellIcon::ArrowRight } else { ShellIcon::ArrowLeft }).accessibility_label(label)
                .when(self.steady_chat() && self.history_candidate(forward).is_some(), |b| b.text_color(cx.theme().foreground))
                .on_activate(self.workspace_destination(forward).is_none(),
                    cx.listener(move |v, _, w, cx| { v.move_workspace_history(forward, w, cx); })));
        }
        controls
    }
}
