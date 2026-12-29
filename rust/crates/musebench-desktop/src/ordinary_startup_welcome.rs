use super::*;
use gpui_kit::{
    base::Popover,
    component::{input::Textarea, Disableable, Icon},
};

#[derive(Default)]
pub(super) struct Choice {
    keys: Option<composer::input::InputKeys>,
    anchor: Option<Selection>,
    picked: Option<Option<String>>,
    open: bool,
    research:Option<usize>,
    quick: Option<(std::sync::Weak<OrdinaryProfile>, String)>,
}

impl Choice {
    pub(super) fn reset_choice(&mut self) {
        self.research=None;
        self.anchor = None;
        self.picked = None;
        self.open = false;
    }
}

impl OrdinaryStartupView {
    pub(super) fn remember_quick_project(&mut self) {
        if let Some(owner) = self
            .selected
            .as_ref()
            .filter(|_| self.selected == self.saved.sidebar.active)
        {
            self.destinations.welcome.quick = Some((
                Arc::downgrade(&self.saved.profile),
                owner.project_id.clone(),
            ));
            self.destinations.welcome.reset_choice();
        }
    }

    fn welcome_destination(&self) -> Option<String> {
        let choice = &self.destinations.welcome;
        if choice.anchor == self.selected {
            if let Some(picked) = &choice.picked {
                return picked.clone();
            }
        }
        self.selected.as_ref().map(|s| s.project_id.clone())
    }

    pub(super) fn choose_welcome_project(
        &mut self,
        id: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.welcome_action_ready(w, cx) {
            return;
        }
        if id
            .as_ref()
            .is_some_and(|id| !self.saved.sidebar.projects.iter().any(|p| &p.id == id))
        {
            return;
        }
        self.destinations.welcome.anchor = self.selected.clone();
        self.destinations.welcome.picked = Some(id);
        self.destinations.welcome.open = false;
        self.navigation
            .request
            .read(cx)
            .focus_handle(cx)
            .focus(w, cx);
        cx.notify();
    }

    // Buttons only act while this surface still owns the navigation slot.
    // Checking marked text at activation also covers mouse clicks during IME input.
    fn welcome_action_ready(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        matches!(self.section, Section::Home | Section::Code)
            && !self.closing
            && !self.opening
            && w.is_visible()
            && w.is_window_active()
            && !self.busy()
            && !self.navigation.reviewing_navigation()
            && !shortcuts::native_composition()
            && !self
                .navigation
                .request
                .update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
    }

    fn submit_welcome(
        &mut self,
        project: &Option<String>,
        profile: &std::sync::Weak<OrdinaryProfile>,
        generation: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.welcome_action_ready(w, cx)
            || self.welcome_destination() != *project
            || !profile.ptr_eq(&Arc::downgrade(&self.saved.profile))
            || self.saved.generation != generation
        {
            return;
        }
        let draft = self.navigation.request.read(cx).value();
        let text = draft.trim();
        if text.is_empty() || draft.contains('\0') || draft.encode_utf16().count() > 12_000 {
            return;
        }
        // A same-named project is not proof that it belongs to Quick chats.
        let quick = self.destinations.welcome.quick.as_ref()
            .filter(|(owner, id)| owner.ptr_eq(profile) && self.saved.sidebar.projects.iter().any(|p| &p.id == id))
            .map(|(_, id)| id.clone());
        let target = project.clone().or(quick);
        if target.as_ref().is_some_and(|id| {
            !self.saved.sidebar.projects.iter().any(|p| &p.id == id)
                && !self.saved.sidebar.active.as_ref().is_some_and(|s| s.project_id == *id)
        }) {
            self.status = "Choose a project again.".into();
            cx.notify();
            return;
        }
        self.destinations.welcome.open = false;
        self.navigate_saved(navigation::Action::WelcomePrompt(target, text.to_owned()), w, cx);
    }


    pub(super) fn welcome_title(active: bool, cx: &App) -> Div {
        // Draw the Code mark in a fixed slot. Its staggered strokes only
        // animate on entry, never on prompt changes or provider activity.
        let ink = cx.theme().primary;
        let mark = div().flex().items_center().justify_center().gap(px(4.)).h(px(40.));
        let draw = move |row: Div, t: f32| {
            row.children([12_f32, 24., 34., 21., 12.].into_iter().enumerate().map(|(i, height)| {
                let travel = ((t - i as f32 * 0.09) / 0.64).clamp(0., 1.);
                let reveal = 1. - (1. - travel).powi(3);
                div().rounded_full().w(px(5.)).h(px(5. + (height - 5.) * reveal))
                    .bg(ink.opacity((0.58 + 0.1 * i as f32) * (0.55 + 0.45 * reveal)))
            }))
        };
        let mark = if cx.reduce_motion() || cx.theme().motion.duration_normal.is_zero() || !active {
            draw(mark, 1.).into_any_element()
        } else {
            mark.with_animation("welcome.brand", Animation::new(Duration::from_millis(390)), draw).into_any_element()
        };
        let heading = div()
            .id("ordinary.welcome.heading")
            .role(Role::Heading)
            .aria_label("What would you like to build?")
            .text_size(px(28.))
            .text_center()
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().foreground)
            .child("What would you like to build?");

        div().flex().flex_col().items_center().gap_3().child(mark).child(heading)
    }

    /// The welcome editor and the new-chat form share the same multiline state.
    pub(super) fn render_welcome(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let busy =
            self.busy() || self.navigation.reviewing_navigation() || self.closing || self.opening;
        let draft = self.navigation.request.read(cx).value();
        let selected_project = self.welcome_destination();
        let focused = self
            .navigation
            .request
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let project_name = selected_project
            .as_ref()
            .and_then(|id| {
                self.saved
                    .sidebar
                    .projects
                    .iter()
                    .chain(self.saved.sidebar.project_focus.iter())
                    .find(|p| &p.id == id)
            })
            .map(|p| p.name.clone());
        let profile = Arc::downgrade(&self.saved.profile);
        let generation = self.saved.generation.clone();
        let mut projects = self.saved.sidebar.projects.iter().collect::<Vec<_>>();
        let has_recent = self.section == Section::Home
            && projects
                .iter()
                .any(|p| self.destinations.recent_position(&p.id).is_some());
        if has_recent {
            projects.sort_by_key(|p| {
                self.destinations
                    .recent_position(&p.id)
                    .unwrap_or(usize::MAX)
            });
        }
        let mut choices = div()
            .id("ordinary.welcome.choices")
            .w(px(280.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .shadow_lg()
            .child(
                Button::new("ordinary.welcome.create-project")
                    .ghost()
                    .w_full()
                    .accessibility_label("New project")
                    .child(workspace_rail::row(ShellIcon::FolderPlus, "New project"))
                    .on_activate(
                        busy,
                        cx.listener(|view, _, w, cx| {
                            if !view.welcome_action_ready(w, cx)
                                || !view.navigate_local_section(Section::Code, w, cx)
                            {
                                return;
                            }
                            view.destinations.welcome.open = false;
                            view.destinations.welcome.picked = None;
                            view.welcome_open = true;
                            view.navigation.show_new_project(w, cx);
                            cx.notify();
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.welcome.none")
                    .ghost()
                    .w_full()
                    .selected(selected_project.is_none())
                    .accessibility_label("No project")
                    .child(workspace_rail::row(ShellIcon::MessageSquare, "No project"))
                    .on_activate(
                        busy,
                        cx.listener(|v, _, w, cx| v.choose_welcome_project(None, w, cx)),
                    ),
            );
        if !self.saved.sidebar.projects.is_empty() {
            choices = choices.child(
                div()
                    .mx_2()
                    .mt_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Projects"),
            );
        }
        for project in projects.iter().take(8) {
            let id = project.id.clone();
            let current = selected_project.as_ref() == Some(&id);
            let expected_profile = profile.clone();
            let expected_generation = generation.clone();
            choices = choices.child(
                Button::new(SharedString::from(format!("ordinary.welcome.project.{id}")))
                    .ghost()
                    .w_full()
                    .selected(current)
                    .accessibility_label(project.name.clone())
                    .child(workspace_rail::row(ShellIcon::Folder, project.name.clone()))
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, w, cx| {
                            if expected_profile.ptr_eq(&Arc::downgrade(&v.saved.profile))
                                && v.saved.generation == expected_generation
                            {
                                v.choose_welcome_project(Some(id.clone()), w, cx);
                            }
                        }),
                    ),
            );
        }
        choices = choices.child(
            Button::new("ordinary.welcome.all-projects")
                .ghost()
                .w_full()
                .justify_start()
                .icon(ShellIcon::FolderOpen)
                .label("All projects")
                .on_activate(
                    busy,
                    cx.listener(|view, _, w, cx| {
                        if view.welcome_action_ready(w, cx)
                            && view.show_sidebar_projects(w, cx)
                        {
                            view.destinations.welcome.open = false;
                            view.welcome_open = true;
                            cx.notify();
                        }
                    }),
                ),
        );

        let chooser = Popover::new("ordinary.welcome.project-picker")
            .offset(px(6.))
            .open(self.destinations.welcome.open)
            .on_open_change(cx.listener(|v, open: &bool, _, cx| {
                v.destinations.welcome.open = *open;
                cx.notify();
            }))
            .trigger(
                Button::new("ordinary.welcome.project-trigger")
                    .ghost()
                    .icon(ShellIcon::Folder)
                    .label(project_name.unwrap_or_else(|| {
                        if selected_project.is_some() {
                            "Selected project".into()
                        } else {
                            "Project".into()
                        }
                    }))
                    .child(Icon::new(ShellIcon::ChevronDown).size(px(13.)))
                    .max_w(px(220.))
                    .disabled(busy),
            )
            .content(move |_, _, _| choices);

        let too_long = draft.encode_utf16().count() > 12_000;
        let picked = selected_project.clone();
        let title = if picked.is_some() {
            "Send in a new project chat"
        } else {
            "Send in Quick chats"
        };
        if self.destinations.welcome.keys.is_none() {
            self.destinations.welcome.keys = Some(composer::input::InputKeys::new(
                &self.navigation.request, window, cx, |v, field, key, w, cx| {
                    let visible = v.section == Section::Home
                        || (v.section == Section::Code && (v.selected.is_none() || v.welcome_open));
                    if !visible || v.destinations.welcome.open || &v.navigation.request != field
                        || !composer::input::submit_key(v, key) || !v.welcome_action_ready(w, cx) {
                        return false;
                    }
                    let destination = v.welcome_destination();
                    let profile = Arc::downgrade(&v.saved.profile);
                    let generation = v.saved.generation.clone();
                    v.submit_welcome(&destination, &profile, &generation, w, cx);
                    true
                }
            ));
        }
        let next = Button::new("ordinary.welcome.continue")
            .primary()
            .w(px(34.))
            .h(px(34.))
            .rounded_full()
            .icon(ShellIcon::ArrowUp)
            .accessibility_label(title)
            .tooltip(title)
            .on_activate(
                busy || too_long || draft.trim().is_empty(),
                cx.listener(move |view, _, w, cx| {
                    view.submit_welcome(&picked, &profile, &generation, w, cx);
                }),
            );

        let editor = self.destinations.welcome.keys.as_ref().unwrap().container()
            .rounded(px(20.))
            .border_1()
            .border_color(if focused {
                cx.theme().ring.opacity(0.72)
            } else {
                cx.theme().border
            })
            .bg(cx.theme().muted)
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Textarea::new(&self.navigation.request)
                    .appearance(false)
                    .bordered(false)
                    .accessibility_id("ordinary.welcome.request")
                    .aria_label("Describe the work you want to do")
                    .disabled(busy),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .child(chooser)
                            .children(selected_project.is_some().then(|| {
                                Button::new("ordinary.welcome.clear-project")
                                    .ghost()
                                    .icon(ShellIcon::X)
                                    .tooltip("Clear project")
                                    .accessibility_label("Clear project")
                                    .on_activate(
                                        busy,
                                        cx.listener(|v, _, w, cx| {
                                            v.choose_welcome_project(None, w, cx)
                                        }),
                                    )
                            })),
                    )
                    .children(self.navigation.creating_chat.then(|| interaction_motion::working(window.is_window_active(), cx)))
                    .child(next),
            )
            .children(too_long.then(|| {
                div()
                    .text_sm()
                    .child("Shorten the request to 12,000 characters.")
            }));
        let mut body = div()
            .w_full()
            .max_w(px(760.))
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .child(Self::welcome_title(window.is_window_active(), cx))
            .child(editor);
        let mut research=div().flex().gap_2().flex_wrap().items_center().justify_center();
        let labels=["Primary sources","Recent sources","Compare sources","Project only"];
        if let Some(scope)=self.destinations.welcome.research{
            for (index,label) in labels.iter().enumerate(){
                research=research.child(Button::new(("research.scope",index)).ghost().label(*label)
                    .selected(index==scope).on_activate(busy,cx.listener(move|v,_,_,cx|{
                        v.destinations.welcome.research=Some(index);cx.notify();
                    })));
            }
            let plan=musebench_core::research::Scope::from_index(scope).map(|s| s.plan()).unwrap_or("Invalid research scope.");
            body=body.child(research).child(div().w_full().p_3().rounded_lg().bg(cx.theme().muted).child(plan)
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Add this plan to your draft, review it, then send when ready.")));
            research=div().flex().gap_2().child(Button::new("research.apply").label("Add research plan")
                .on_activate(busy||draft.trim().is_empty()||(scope==3&&selected_project.is_none()),cx.listener(move|v,_,w,cx|{
                    if !v.welcome_action_ready(w,cx)||v.destinations.welcome.research!=Some(scope)||(scope==3&&v.welcome_destination().is_none()){return;}
                    v.navigation.request.update(cx,|f,cx|{
                        let question=f.value();
                        if question.trim().is_empty(){return;}
                        if let Some(draft) = musebench_core::research::Scope::from_index(scope).and_then(|s| s.draft(&question, true)) {
                            f.set_value(draft,w,cx);
                        }
                    });
                    v.destinations.welcome.research=None;cx.notify();
                }))).child(Button::new("research.cancel").ghost().label("Cancel").on_activate(false,cx.listener(|v,_,_,cx|{v.destinations.welcome.research=None;cx.notify();})));
        }else{
            for (id, icon, label, prompt) in [
                ("welcome.build", ShellIcon::CodeXml, "Build a page", "Build a responsive page for "),
                ("welcome.review", ShellIcon::FileDiff, "Review changes", "Review the current changes for bugs and missing tests. "),
            ] {
                research = research.child(Button::new(id).ghost().outline().rounded_full().px_3().icon(icon)
                    .label(label).tooltip("Add to draft").on_activate(busy, cx.listener(move |v, _, w, cx| {
                        if !v.welcome_action_ready(w, cx) { return; }
                        v.navigation.request.update(cx, |field, cx| {
                            let current = field.value();
                            let text = if current.trim().is_empty() {
                                prompt.to_owned()
                            } else if current.starts_with(prompt) {
                                current.to_string()
                            } else {
                                format!("{prompt}{current}")
                            };
                            if text.encode_utf16().count() <= 12_000 {
                                field.set_value(text, w, cx);
                            }
                        });
                        v.navigation.request.read(cx).focus_handle(cx).focus(w, cx);
                        cx.notify();
                    })));
            }
            research=research.child(Button::new("research.start").ghost().outline().rounded_full().px_3().icon(ShellIcon::Search).label("Research").on_activate(busy,cx.listener(|v,_,w,cx|{
                v.destinations.welcome.research=Some(0);v.navigation.request.read(cx).focus_handle(cx).focus(w,cx);cx.notify();
            })));
        }
        body=body.child(research);
        if has_recent && self.appearance.collapsed() {
            let mut recents = div().w_full().flex().flex_col().gap_1().mt_3().child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .px_2()
                    .child("Recent projects"),
            );
            for project in projects.iter().filter(|p| self.destinations.recent_position(&p.id).is_some()).take(3) {
                let id = project.id.clone();
                recents = recents.child(
                    Button::new(SharedString::from(format!("ordinary.welcome.recent.{id}")))
                        .ghost()
                        .w_full()
                        .accessibility_label(format!("Open {}", project.name))
                        .child(workspace_rail::row(
                            ShellIcon::FolderOpen,
                            project.name.clone(),
                        ))
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, w, cx| {
                                if v.welcome_action_ready(w, cx)
                                    && v.saved.sidebar.projects.iter().any(|p| p.id == id)
                                {
                                    v.open_project_overview(id.clone(), w, cx);
                                }
                            }),
                        ),
                );
            }
            body = body.child(recents);
        }
        div()
            .id("ordinary.welcome")
            .role(Role::Group)
            .aria_label("New chat")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_4()
                    .py_8()
                    .child(body),
            )
    }
}
