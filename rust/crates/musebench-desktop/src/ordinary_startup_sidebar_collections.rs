use gpui_kit::prelude::FluentBuilder;
use super::*;
use gpui_kit::component::Icon;
use musebench_platform::ordinary_profile::{SidebarCollection, SidebarSection};

#[path = "ordinary_startup_sidebar_traversal.rs"]
mod traversal;

#[derive(Default)]
pub(super) struct Collections {
    request: Option<Arc<SidebarSection>>,
    page: Option<Arc<SidebarCollection>>,
    pending: bool,
    changed: bool,
}
impl Collections {
    pub(super) fn restored(page: SidebarCollection) -> Self {
        Self {
            request: Some(Arc::new(page.section.clone())),
            page: Some(Arc::new(page)),
            pending: false,
            changed: false,
        }
    }
    pub(super) fn token(&self) -> Option<Arc<SidebarSection>> {
        self.request.clone()
    }
    pub(super) fn settled(&self) -> bool {
        !self.pending && !self.changed
    }
    pub(super) fn visible_page(&self) -> Option<(SidebarSection, usize)> {
        let page = self.page.as_ref()?;
        Some((page.section.clone(), page.start))
    }
    fn shows(&self, section: &SidebarSection) -> bool {
        self.request.as_deref() == Some(section)
    }
}

impl OrdinaryStartupView {
    pub(super) fn visible_chat_rows(&self) -> &[musebench_platform::ordinary_profile::SidebarChat] {
        let sidebar = &self.saved.sidebar;
        let data = &sidebar.collections;
        // Only collection rows have a visible parent and a rendered focus target.
        // The selected project's bootstrap task page remains available to navigation.
        data.page.as_ref().filter(|page| {
            !data.pending && data.shows(&page.section) && match &page.section {
                SidebarSection::Pinned | SidebarSection::Recents => true,
                SidebarSection::Chats(id) => self.project_is_expanded(id),
                _ => false,
            }
        }).map_or(&[][..], |page| page.rows.as_slice())
    }

    pub(super) fn prepare_sidebar_chat_focus(&mut self, cx: &mut Context<Self>) {
        // A pinned/recent chat can also appear in the project list. Each
        // occurrence needs its own focus handle, even for the same task.
        let listed = self.visible_chat_rows();
        let keys = listed.iter().map(|r| (&r.project_id, &r.id, true));
        let old = &self.keyboard.chat_rows;
        if keys.clone().eq(old.iter().map(|r| (&r.project, &r.id, r.listed))) {
            return;
        }
        self.keyboard.chat_rows = keys.map(|(project, id, listed)| {
            let prior = old.iter().find(|r| r.listed == listed && r.project == *project && r.id == *id);
            shortcuts::ChatFocus {
                project: project.clone(),
                id: id.clone(),
                listed,
                focus: prior.map_or_else(|| cx.focus_handle(), |r| r.focus.clone()),
                anchor: ScrollAnchor::for_handle(self.keyboard.sidebar_scroll.clone()),
            }
        }).collect();
    }

    pub(super) fn sidebar_chat_button(&self, project: &str, id: &str, listed: bool, button: Button) -> Stateful<Div> {
        let anchor = div().id(SharedString::from(format!("ordinary.sidebar.anchor.{listed}.{project}.{id}")));
        let Some(row) = self.keyboard.chat_rows.iter().find(|r|
            r.listed == listed && r.project == project && r.id == id
        ) else { return anchor.child(button) };
        anchor.anchor_scroll(Some(row.anchor.clone())).child(button.track_focus(&row.focus))
    }

    pub(super) fn adjacent_visible_chat(&self, previous: bool) -> Option<navigation::Action> {
        let sidebar = &self.saved.sidebar;
        let data = &sidebar.collections;
        if self.selected != sidebar.active || self.page_changed || self.project_page_changed
            || data.pending || data.changed
        {
            return None;
        }
        let listed = self.visible_chat_rows();
        let rows: Vec<_> = listed.iter().map(|r| (r.project_id.as_str(), r.id.as_str()))
            .collect();
        let current = self.selected.as_ref().and_then(|s| {
            Some((s.project_id.as_str(), s.task_id.as_deref()?))
        });
        let index = traversal::adjacent(&rows, current, previous)?;
        listed.get(index).cloned().map(navigation::Action::Listed)
    }

    fn browse_collection(
        &mut self,
        section: SidebarSection,
        direction: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.browse_collection_at(section, direction, None, w, cx);
    }

    // The bootstrap task page is anchored to the selected chat. Its order
    // matches the project collection, whose pages use a different size.
    pub(super) fn reveal_selected_chat(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(selected) = self.selected.clone() else { return; };
        if self.saved.sidebar.active.as_ref() != Some(&selected)
            || !self.saved.sidebar.projects.iter().any(|p| p.id == selected.project_id)
        {
            return;
        }
        let section = SidebarSection::Chats(selected.project_id.clone());
        let Some(id) = selected.task_id.as_deref() else {
            if !self.saved.sidebar.collections.shows(&section) {
                self.browse_collection(section, None, w, cx);
            }
            return;
        };
        if self.visible_chat_rows().iter().any(|r| r.project_id == selected.project_id && r.id == id)
            && self.saved.sidebar.collections.shows(&section)
        {
            return;
        }
        let Some(index) = self.saved.sidebar.tasks.iter()
            .position(|r| r.project_id == selected.project_id && r.id == id)
        else { return; };
        let start = match self.saved.sidebar.chat_page.as_ref() {
            Some(page) if page.project_id == selected.project_id => page.start,
            Some(_) => return,
            None => 0,
        };
        let Some(position) = start.checked_add(index) else { return; };
        self.browse_collection_at(section, None, Some((position, selected)), w, cx);
    }

    fn browse_collection_at(
        &mut self,
        section: SidebarSection,
        direction: Option<bool>,
        reveal: Option<(usize, Selection)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing || self.opening || self.has_full_view() {
            return;
        }
        let data = &mut self.saved.sidebar.collections;
        let previous = data.page.clone().filter(|old| old.section == section);
        if direction.is_some() && (previous.is_none() || data.pending || data.changed) {
            return;
        }
        let token = Arc::new(section);
        data.request = Some(token.clone());
        data.pending = true;
        data.changed = false;
        data.page = previous.clone();
        let profile = self.saved.profile.clone();
        let which = token.clone();
        let position = reveal.as_ref().map(|(position, _)| *position);
        let read = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(6);
            match (previous, direction, position) {
                (_, _, Some(position)) => SidebarCollection::containing(profile, (*which).clone(), position, deadline),
                (Some(old), Some(forward), _) => old.page(profile, forward, deadline),
                _ => SidebarCollection::open(profile, (*which).clone(), deadline),
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, _, cx| {
                let data = &mut this.saved.sidebar.collections;
                if !data
                    .request
                    .as_ref()
                    .is_some_and(|r| Arc::ptr_eq(&token, r))
                {
                    return;
                }
                if reveal.as_ref().is_some_and(|(_, selected)| this.selected.as_ref() != Some(selected)
                    || this.saved.sidebar.active.as_ref() != Some(selected))
                {
                    *data = Collections::default();
                    cx.notify();
                    return;
                }
                data.pending = false;
                match result {
                    Ok(page) if reveal.as_ref().is_none_or(|(_, selected)| page.rows.iter().any(|r|
                        r.project_id == selected.project_id && Some(r.id.as_str()) == selected.task_id.as_deref())) => {
                        data.page = Some(Arc::new(page));
                    }
                    Ok(_) | Err(_) => {
                        data.page = None;
                        data.changed = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_collection(
        &mut self,
        section: SidebarSection,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saved.sidebar.collections.shows(&section) {
            self.saved.sidebar.collections = Collections::default();
            cx.notify();
        } else {
            self.browse_collection(section, None, w, cx);
        }
    }

    fn project_is_expanded(&self, id: &str) -> bool {
        matches!(self.saved.sidebar.collections.request.as_deref(),Some(SidebarSection::Chats(p)) if p==id)
            && self.saved.sidebar.projects.iter().any(|p| p.id == id)
    }
    pub(super) fn expand_project_button(
        &self,
        project: &Project,
        _busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = project.id.clone();
        let open = self.project_is_expanded(&id);
        let label = format!(
            "{} chats in {}",
            if open { "Collapse" } else { "Expand" },
            project.name
        );
        div()
            .id(SharedString::from(format!("ordinary.project.toggle.{id}")))
            .role(Role::Group)
            .aria_label(label)
            .child(
                Button::new(SharedString::from(format!("ordinary.project.expand.{id}")))
                    .ghost().w(px(24.)).h(px(28.)).px(px(0.))
                    .accessibility_label(format!("{} chats in {}", if open { "Collapse" } else { "Expand" }, project.name))
                    .child(Icon::new(if open { ShellIcon::ChevronDown } else { ShellIcon::ChevronRight })
                        .size(px(14.)).text_color(cx.theme().muted_foreground))
                    .on_activate(
                        false,
                        cx.listener(move |this, _, w, cx| {
                            if this.saved.sidebar.projects.iter().any(|p| p.id == id) {
                                this.toggle_collection(SidebarSection::Chats(id.clone()), w, cx);
                            }
                        }),
                    ),
            )
    }
    pub(super) fn render_collections<T: gpui::ParentElement>(
        &self,
        sidebar: T,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> T {
        let mut side = sidebar;
        for (id, name, section) in [
            ("ordinary.sidebar.pinned", "Pinned", SidebarSection::Pinned),
            (
                "ordinary.sidebar.recent",
                "Recents",
                SidebarSection::Recents,
            ),
        ] {
            let active = self.saved.sidebar.collections.shows(&section);
            let destination = section.clone();
            let content = div().w_full().min_w_0().flex().items_center().gap_2()
                .child(Icon::new(if active { ShellIcon::ChevronDown } else { ShellIcon::ChevronRight })
                    .size(px(14.)).flex_none().text_color(cx.theme().muted_foreground))
                .child(div().text_size(px(13.)).text_color(cx.theme().muted_foreground).child(name));
            let toggle = Button::new(id).ghost().w_full().h(px(30.)).px_2()
                    .accessibility_label(format!("{} {name}", if active { "Collapse" } else { "Expand" }))
                    .child(content)
                    .on_activate(
                        false,
                        cx.listener(move |this, _, w, cx| {
                            this.toggle_collection(section.clone(), w, cx)
                        }),
                    );
            side = side.child(self.sidebar_collection_drop_target(toggle, destination, cx));
            if active {
                side = side.child(self.collection_rows(busy, cx));
            }
        }
        side
    }
    pub(super) fn render_expanded_project<T: gpui::ParentElement>(
        &self,
        sidebar: T,
        project: &Project,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> T {
        if self.project_is_expanded(&project.id) {
            sidebar.child(self.collection_rows(busy, cx))
        } else {
            sidebar
        }
    }

    fn collection_rows(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let data = &self.saved.sidebar.collections;
        let mut output = div()
            .flex()
            .flex_col()
            .pl_3()
            .min_w_0()
            .w_full();
        let Some(token) = data.request.clone() else {
            return output;
        };
        if data.pending {
            return output.child(div().px_2().py_1().text_xs()
                .text_color(cx.theme().muted_foreground).child("Loading chats…"));
        }
        let refresh_token = token.clone();
        let refresh = Button::new("ordinary.sidebar.collection.refresh")
            .ghost().w(px(26.)).h(px(26.)).px(px(0.))
            .accessibility_label("Refresh chat list").tooltip("Refresh chat list")
            .child(Icon::new(ShellIcon::RefreshCw).size(px(14.))
                .text_color(cx.theme().muted_foreground))
            .on_activate(
                false,
                cx.listener(move |this, _, w, cx| {
                    if this
                        .saved
                        .sidebar
                        .collections
                        .request
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(t, &refresh_token))
                    {
                        this.browse_collection((*refresh_token).clone(), None, w, cx);
                    }
                }),
            );
        let Some(page) = &data.page else {
            return output.child(div().flex().items_center().gap_1().px_1()
                .child(div().flex_1().min_w_0().px_1().py_1().text_xs().text_color(cx.theme().muted_foreground)
                    .child("Chat list unavailable. Check the project folders and refresh."))
                .child(refresh));
        };
        if page.rows.is_empty() {
            return output.child(div().flex().items_center().gap_1().px_1()
                .child(div().flex_1().min_w_0().px_1().py_1().text_xs().text_color(cx.theme().muted_foreground).child(match &page.section {
                    SidebarSection::Pinned => "No pinned chats.",
                    SidebarSection::Recents => "No recent chats.",
                    _ => "No chats in this project.",
                }))
                .child(refresh));
        }
        for row in &page.rows {
            let current = self
                .selected
                .as_ref()
                .is_some_and(|s| s.project_id == row.project_id && s.task_id.as_ref() == Some(&row.id));
            let visible = token.clone();
            let entry = row.clone();
            let show_project = !matches!(page.section, SidebarSection::Chats(_));
            let label = if current { format!("{} (selected)", row.title) } else { row.title.clone() };
            let mut details = div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(13.)).overflow_hidden().whitespace_nowrap().text_ellipsis()
                    .child(row.title.clone()));
            if show_project {
                details = details.child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .overflow_hidden().whitespace_nowrap().text_ellipsis().child(row.project_name.clone()));
            }
            let content = div().w_full().min_w_0().flex().items_center().gap_2()
                .when(!show_project,|row|row.pl_4())
                .children((row.pinned && !show_project).then(||Icon::new(ShellIcon::Pin)
                    .size(px(14.)).flex_none().text_color(cx.theme().muted_foreground)))
                .child(details);
            let group = div().w_full().min_w_0().child(self.sidebar_chat_button(
                &row.project_id, &row.id, true,
                Button::new(SharedString::from(format!("ordinary.sidebar.collection.chat.{}",row.id)))
                    .ghost().selected(current).w_full().h(px(if show_project { 42. } else { 32. })).px_2()
                    .accessibility_label(label).child(content)
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, w, cx| {
                            let state = &this.saved.sidebar.collections;
                            if !state.pending
                                && state
                                    .request
                                    .as_ref()
                                    .is_some_and(|t| Arc::ptr_eq(t, &visible))
                            {
                                this.navigate_saved(
                                    navigation::Action::Listed(entry.clone()),
                                    w,
                                    cx,
                                );
                            }
                        }),
                    ),
            ));
            output = output.child(self.sidebar_key_row(
                page.section.clone(),
                row.id.clone(),
                row.project_id.clone(),
                row.title.clone(),
                Some(row.updated_at.clone()),
                group,
                cx,
            ));
        }
        let mut actions = div().flex().items_center().gap_1();
        for (forward, show, label) in [
            (false, page.start > 0, "Previous"),
            (true, page.more(), "Next"),
        ] {
            if show {
                let reviewed = token.clone();
                actions = actions.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.sidebar.collection.{label}"
                    )))
                    .ghost().h(px(26.)).px_1().text_xs()
                    .label(label)
                    .on_activate(
                        false,
                        cx.listener(move |this, _, w, cx| {
                            if this
                                .saved
                                .sidebar
                                .collections
                                .request
                                .as_ref()
                                .is_some_and(|t| Arc::ptr_eq(t, &reviewed))
                            {
                                this.browse_collection((*reviewed).clone(), Some(forward), w, cx);
                            }
                        }),
                    ),
                );
            }
        }
        let mut footer = div().w_full().flex().items_center().gap_1().px_1();
        let mut count = div().flex_1().min_w_0();
        if page.start > 0 || page.more() {
            count = count.text_xs().text_color(cx.theme().muted_foreground)
                .child(format!("{}–{} of {}", page.start + 1, page.start + page.rows.len(), page.total));
        }
        footer = footer.child(count).child(actions.child(refresh));
        output.child(footer)
    }
}
