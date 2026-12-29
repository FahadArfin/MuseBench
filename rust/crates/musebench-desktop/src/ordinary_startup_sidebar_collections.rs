use gpui_kit::prelude::FluentBuilder;
use super::*;
use gpui_kit::component::Icon;
use musebench_platform::ordinary_profile::{SidebarChat, SidebarCollection, SidebarSection};

#[path = "ordinary_startup_sidebar_traversal.rs"]
mod traversal;

#[derive(Default)]
pub(super) struct Collections(Vec<OpenList>);

struct OpenList {
    token: Arc<SidebarSection>,
    page: Option<Arc<SidebarCollection>>,
    pending: bool,
    changed: bool,
}

impl Collections {
    pub(super) fn restore(&mut self, page: SidebarCollection) {
        self.close(&page.section);
        self.0.push(OpenList { token: Arc::new(page.section.clone()), page: Some(Arc::new(page)), pending: false, changed: false });
    }
    fn close(&mut self, section: &SidebarSection) {
        self.0.retain(|list| list.token.as_ref() != section);
    }
    fn get(&self, section: &SidebarSection) -> Option<&OpenList> {
        self.0.iter().find(|list| list.token.as_ref() == section)
    }
    pub(super) fn token(&self, section: &SidebarSection) -> Option<Arc<SidebarSection>> {
        self.get(section).map(|list| list.token.clone())
    }
    fn current(&self, token: &Arc<SidebarSection>) -> bool {
        self.get(token).is_some_and(|list| Arc::ptr_eq(token, &list.token))
    }
    pub(super) fn settled(&self) -> bool {
        self.0.iter().all(|list| !list.pending && !list.changed)
    }
    pub(super) fn pages(&self) -> Vec<(SidebarSection, usize)> {
        self.0.iter().filter_map(|l| l.page.as_ref().map(|p| (p.section.clone(),p.start))).collect()
    }
    fn shows(&self, section: &SidebarSection) -> bool { self.get(section).is_some() }
}

// A click during a read replaces the previous intent. Never race two saved
// selections, and never replay a row from a replaced sidebar page.
pub(super) struct SidebarSwitch {
    destination: Selection,
    pending: Option<(Arc<SidebarSection>, SidebarChat)>,
}

impl SidebarSwitch {
    pub(super) fn new(row: &SidebarChat) -> Self {
        Self {
            destination: Selection { project_id: row.project_id.clone(), task_id: Some(row.id.clone()) },
            pending: None,
        }
    }

    fn request(&mut self, token: &Arc<SidebarSection>, row: &SidebarChat) {
        let same = self.destination.project_id == row.project_id
            && self.destination.task_id.as_ref() == Some(&row.id);
        self.pending = (!same).then(|| (token.clone(), row.clone()));
    }
}

impl OrdinaryStartupView {
    pub(super) fn finish_sidebar_switch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.sidebar_switch.is_none() || self.navigation.switching_chat
            || self.opening_chat_editor() { return; }
        let Some(SidebarSwitch { destination, pending: Some((token, row)) }) =
            self.navigation.sidebar_switch.take() else { return; };
        if self.section == Section::Code && !self.closing && !self.welcome_open
            && self.selected.as_ref() == Some(&destination) && self.saved.sidebar.active == self.selected
            && self.composer.preview_ready(&self.selected) && self.saved.sidebar.collections.current(&token)
            && self.section_rows(&token).iter().any(|r| r.id == row.id && r.project_id == row.project_id)
        {
            self.navigate_saved(navigation::Action::Listed(row), w, cx);
        }
    }

    pub(super) fn section_rows(&self, section: &SidebarSection) -> &[musebench_platform::ordinary_profile::SidebarChat] {
        if matches!(section, SidebarSection::Chats(id) if self.projects_collapsed || !self.project_is_expanded(id)) {
            return &[];
        }
        self.saved.sidebar.collections.get(section).filter(|list| !list.pending)
            .and_then(|list| list.page.as_ref()).map_or(&[], |p| p.rows.as_slice())
    }
    // Each page owns a contiguous run of rows. Borrow it instead of copying
    // every project id and materializing the entire list on each repaint.
    fn visible_chat_rows(&self) -> impl Iterator<Item = (&SidebarSection, &musebench_platform::ordinary_profile::SidebarChat)> + '_ {
        let sidebar = &self.saved.sidebar;
        self.group_order().into_iter().flat_map(move |group| {
            let first = match group {
                0 => sidebar.collections.get(&SidebarSection::Pinned),
                1 => sidebar.collections.get(&SidebarSection::Recents),
                _ => None,
            };
            let projects = if group == 2 && !self.projects_collapsed {
                sidebar.projects.as_slice()
            } else { &[] };
            first.into_iter().chain(projects.iter().filter_map(|p|
                sidebar.collections.get(&SidebarSection::Chats(p.id.clone()))))
        }).filter(|list| !list.pending)
          .filter_map(|list| list.page.as_deref())
          .flat_map(|page| page.rows.iter().map(move |row| (&page.section, row)))
    }

    pub(super) fn prepare_sidebar_chat_focus(&mut self, cx: &mut Context<Self>) {
        let old = &self.keyboard.chat_rows;
        fn key(r: &shortcuts::ChatFocus) -> (&SidebarSection, &String, &String) { (&r.section, &r.project, &r.id) }
        if self.visible_chat_rows().map(|(section, r)| (section, &r.project_id, &r.id))
            .eq(old.iter().map(key)) { return; }

        // A pinned chat may also appear in Recents and in its project.
        // Reuse only that occurrence's focus handle when groups move.
        let prior: std::collections::HashMap<_, _> =
            old.iter().map(|r| (key(r), &r.focus)).collect();
        let mut starts = std::collections::HashMap::new();
        let rows = self.visible_chat_rows().enumerate().map(|(i, (section, r))| {
            starts.entry(section.clone()).or_insert(i);
            let handle = prior.get(&(section, &r.project_id, &r.id)).copied();
            shortcuts::ChatFocus {
                project: r.project_id.clone(),
                id: r.id.clone(),
                section: section.clone(),
                focus: handle.cloned().unwrap_or_else(|| cx.focus_handle()),
                anchor: ScrollAnchor::for_handle(self.keyboard.sidebar_scroll.clone()),
            }
        }).collect();
        self.keyboard.chat_rows = rows;
        self.keyboard.chat_starts = starts;
    }

    pub(super) fn numbered_chat(&self, index: usize) -> Option<navigation::Action> {
        let sidebar=&self.saved.sidebar;
        if self.selected!=sidebar.active || self.page_changed || self.project_page_changed
            || !sidebar.collections.settled() {return None;}
        self.visible_chat_rows().nth(index).map(|(_,row)|navigation::Action::Listed(row.clone()))
    }
    pub(super) fn adjacent_visible_chat(&self, previous: bool) -> Option<navigation::Action> {
        let sidebar = &self.saved.sidebar;
        let data = &sidebar.collections;
        if self.selected != sidebar.active || self.page_changed || self.project_page_changed
            || !data.settled()
        {
            return None;
        }
        let listed: Vec<_> = self.visible_chat_rows().collect();
        let rows: Vec<_> = listed.iter().map(|(_,r)| (r.project_id.as_str(), r.id.as_str()))
            .collect();
        let current = self.selected.as_ref().and_then(|s| {
            Some((s.project_id.as_str(), s.task_id.as_deref()?))
        });
        let index = traversal::adjacent(&rows, current, previous)?;
        listed.get(index).map(|(_,row)| (*row).clone()).map(navigation::Action::Listed)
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
        if self.section_rows(&section).iter().any(|r| r.project_id == selected.project_id && r.id == id)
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
        let old = data.get(&section);
        let previous = old.and_then(|l| l.page.clone());
        if direction.is_some() && (previous.is_none() || old.is_some_and(|l| l.pending || l.changed)) {
            return;
        }
        data.close(&section);
        let token = Arc::new(section);
        data.0.push(OpenList { token: token.clone(), pending: true, changed: false, page: previous.clone() });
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
                if !data.current(&token) { return; }
                if reveal.as_ref().is_some_and(|(_, selected)| this.selected.as_ref() != Some(selected)
                    || this.saved.sidebar.active.as_ref() != Some(selected))
                {
                    data.close(&token);
                    cx.notify();
                    return;
                }
                let Some(data) = data.0.iter_mut().find(|l| Arc::ptr_eq(&l.token,&token)) else { return; };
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
            self.saved.sidebar.collections.close(&section);
            cx.notify();
        } else {
            self.browse_collection(section, None, w, cx);
        }
    }

    fn project_is_expanded(&self, id: &str) -> bool {
        self.saved.sidebar.collections.shows(&SidebarSection::Chats(id.to_owned()))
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
                    .ghost().w(px(26.)).h(px(28.)).rounded(px(9.)).px(px(0.))
                    .toggled(open)
                    .accessibility_label(format!("{} chats in {}", if open { "Collapse" } else { "Expand" }, project.name))
                    .child(Icon::new(if open { ShellIcon::FolderOpen } else { ShellIcon::Folder })
                        .size(px(16.)).text_color(if open { cx.theme().foreground } else { cx.theme().muted_foreground }))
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
    pub(super) fn render_collection<T: gpui::ParentElement>(
        &self, group: u8,
        sidebar: T,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> T {
        let mut side = sidebar;
        let (id, name, section) = [
            ("ordinary.sidebar.pinned", "Pinned", SidebarSection::Pinned),
            (
                "ordinary.sidebar.recent",
                "Recents",
                SidebarSection::Recents,
            ),
        ][group as usize].clone();
        {
            let active = self.saved.sidebar.collections.shows(&section);
            let destination = section.clone();
            let content = workspace_rail::section_label(name, active, cx);
            let toggle = Button::new(id).ghost().w_full().h(px(30.)).px_2().rounded(px(10.))
                    .toggled(active)
                    .accessibility_label(format!("{} {name}", if active { "Collapse" } else { "Expand" }))
                    .child(content)
                    .on_activate(
                        false,
                        cx.listener(move |this, _, w, cx| {
                            this.toggle_collection(section.clone(), w, cx)
                        }),
                    );
            let heading = self.sidebar_collection_drop_target(toggle, destination.clone(), cx);
            side = side.child(self.group_heading(group, heading, cx));
            if active {
                side = side.child(self.collection_rows(&destination, busy, cx));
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
            sidebar.child(self.collection_rows(&SidebarSection::Chats(project.id.clone()), busy, cx))
        } else {
            sidebar
        }
    }

    fn collection_rows(&self, section: &SidebarSection, busy: bool, cx: &mut Context<Self>) -> Div {
        let data = &self.saved.sidebar.collections;
        let mut output = div()
            .flex()
            .flex_col()
            .pl_3()
            .min_w_0()
            .w_full();
        let Some(data) = data.get(section) else {
            return output;
        };
        let token = data.token.clone();
        let show_project = !matches!(section, SidebarSection::Chats(_));
        let row_height = if show_project { 44. } else { 32. };
        let Some(page) = &data.page else {
            if data.pending { return output; }
            return output.child(
                Button::new(SharedString::from(format!("ordinary.sidebar.retry.{section:?}")))
                    .ghost().h(px(30.)).rounded(px(10.)).text_xs()
                    .label("Retry chats").accessibility_label("Retry loading chats")
                    .on_activate(busy, cx.listener(move |this, _, w, cx| {
                        if this.saved.sidebar.collections.current(&token) {
                            this.browse_collection((*token).clone(), None, w, cx);
                        }
                    })),
            );
        };
        if page.rows.is_empty() { return output; }
        let start = self.keyboard.chat_starts.get(section).copied();
        for (offset, row) in page.rows.iter().enumerate() {
            let current = self.section == Section::Code && !self.welcome_open && self
                .selected
                .as_ref()
                .is_some_and(|s| s.project_id == row.project_id && s.task_id.as_ref() == Some(&row.id));
            let mut details = div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_size(px(13.)).overflow_hidden().whitespace_nowrap().text_ellipsis()
                    .when(current, |title| title.text_color(cx.theme().foreground).font_weight(FontWeight::SEMIBOLD))
                    .child(row.title.clone()));
            if show_project {
                details = details.child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .overflow_hidden().whitespace_nowrap().text_ellipsis().child(row.project_name.clone()));
            }
            let content = workspace_rail::chat_line(current, self.motion.marker_age, cx)
                .when(!show_project,|row|row.pl_1())
                .children((row.pinned && !show_project).then(||Icon::new(ShellIcon::Pin)
                    .size(px(14.)).flex_none().text_color(cx.theme().muted_foreground)))
                .child(details);
            // Preserve the previous page's layout during paging without
            // providing stale activation, focus, shortcut or drag targets.
            if data.pending {
                output = output.child(div().flex().w_full().items_center().h(px(row_height)).px_3()
                    .text_color(cx.theme().muted_foreground).child(content));
                continue;
            }
            let visible = token.clone();
            let entry = row.clone();
            let label = if current { format!("{} (selected)", row.title) } else { row.title.clone() };
            let focus = start.and_then(|base| {
                let i = base + offset;
                self.keyboard.chat_rows.get(i).filter(|r|
                    &r.section == section && r.project == row.project_id && r.id == row.id
                ).map(|r| (i, r))
            });
            let position = focus.map(|(i, _)| i).filter(|i| *i < 9);
            let hint=position.map_or_else(||row.title.clone(),|i|format!("{}   Ctrl+{}",row.title,i+1));
            let button = Button::new(SharedString::from(format!("ordinary.sidebar.collection.chat.{section:?}.{}",row.id)))
                    .ghost().w_full().h(px(row_height)).rounded(px(16.)).px_3()
                    .accessibility_label(label).tooltip(hint).child(content)
                    .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
                    .on_activate(
                        busy && self.navigation.sidebar_switch.is_none(),
                        cx.listener(move |this, _, w, cx| {
                            if !this.saved.sidebar.collections.current(&visible) { return; }
                            if let Some(switch) = &mut this.navigation.sidebar_switch {
                                switch.request(&visible, &entry);
                                return;
                            }
                            if current && this.composer.preview_ready(&this.selected)
                                && !this.has_full_view() && !this.chat_find_open()
                                && this.can_toggle_chat_focus() && !this.chat_focus_navigation_open()
                                && !this.summary_diff_visible() && !this.at_search_hit
                                && this.selected.as_ref().is_some_and(|s| s.project_id == entry.project_id
                                    && s.task_id.as_ref() == Some(&entry.id))
                            {
                                return;
                            }
                            this.navigate_saved(navigation::Action::Listed(entry.clone()), w, cx);
                        }),
                    );
            let anchor = div();
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            let anchor = {
                let id = row.id.clone();
                anchor.on_children_prepainted(move |bounds, _, _| {
                    if let Some(b) = bounds.first() {
                        super::local_cli::private_window::chat_enter::record_row(&id, b.center());
                    }
                })
            };
            let anchor = anchor.id(SharedString::from(format!(
                "ordinary.sidebar.anchor.{section:?}.{}.{}", row.project_id, row.id
            )));
            let anchor = match focus {
                Some((_, entry)) => anchor.anchor_scroll(Some(entry.anchor.clone()))
                    .child(button.track_focus(&entry.focus)),
                None => anchor.child(button),
            };
            let group = div().w_full().min_w_0().child(anchor);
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
        if data.pending {
            return output.children((page.start > 0 || page.more()).then(|| div().h(px(26.))));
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
                        "ordinary.sidebar.collection.{section:?}.{label}"
                    )))
                    .ghost().h(px(26.)).px_1().text_xs()
                    .label(label)
                    .on_activate(
                        false,
                        cx.listener(move |this, _, w, cx| {
                            if this.saved.sidebar.collections.current(&reviewed) {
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
        else { return output; }
        footer = footer.child(count).child(actions);
        output.child(footer)
    }
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn sidebar_sections_keep_independent_requests_and_reject_late_results() {
    let mut lists = Collections::default();
    let mut open = |section: SidebarSection| {
        let token = Arc::new(section);
        lists.0.push(OpenList {token: token.clone(), page: None, pending: true, changed: false});
        token
    };
    let pins = open(SidebarSection::Pinned);
    let recent = open(SidebarSection::Recents);
    let one = open(SidebarSection::Chats("one".into()));
    let two = open(SidebarSection::Chats("two".into()));
    lists.close(&one);
    assert!(!lists.current(&one));
    assert!(lists.current(&pins) && lists.current(&recent) && lists.current(&two));
    lists.close(&pins);
    assert!(lists.current(&two) && lists.current(&recent));
    assert!(!lists.current(&Arc::new(SidebarSection::Recents)));
}

#[derive(Clone)]
struct GroupDrag { id: u8, order: [u8;3] }

impl gpui_kit::Render for GroupDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().bg(cx.theme().popover).text_color(cx.theme().foreground).rounded_full()
            .shadow_md().px_3().py_1().child(["Pinned","Recents","Projects"][self.id as usize])
    }
}

fn move_group(mut order: [u8;3], from: u8, to: u8) -> Option<[u8;3]> {
    let i = order.iter().position(|&g|g == from)?;
    let j = order.iter().position(|&g|g == to)?;
    if i < j { order[i..=j].rotate_left(1); }
    else if i > j { order[j..=i].rotate_right(1); }
    else { return None; }
    Some(order)
}
impl OrdinaryStartupView {
    pub(super) fn group_order(&self) -> [u8;3] {
        self.appearance.review.as_ref().map_or([0,1,2], |r|r.value.sidebar_groups)
    }
    pub(super) fn group_heading(&self, id: u8, heading: Div, cx: &mut Context<Self>) -> impl IntoElement {
        let order = self.group_order();
        div().id(("sidebar.group", id as usize)).w_full().rounded_lg().child(heading)
            .on_drag(GroupDrag{id,order}, |item,_,_,cx|cx.new(|_|item.clone()))
            .drag_over::<GroupDrag>(move |style,source,_,cx|{
                if source.id==id {style} else {style.bg(cx.theme().primary.opacity(0.18))}
            })
            .on_drop(cx.listener(move |v, source: &GroupDrag, w, cx| {
                if v.group_order()!=source.order || !w.is_window_active() || v.appearance.writing {return;}
                let Some(review)=v.appearance.review.clone() else{return};
                let Some(updated)=move_group(source.order,source.id,id) else{return};
                let mut next=review.value.clone();
                next.sidebar_groups=updated;
                v.commit_appearance(review,next,"sidebarGroupOrder",w,cx);
            }))
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn sidebar_group_moves_both_ways_without_changing_neighbors() {
    assert_eq!(move_group([0,1,2],2,0),Some([2,0,1]));
    assert_eq!(move_group([2,0,1],2,1),Some([0,1,2]));
    assert_eq!(move_group([1,2,0],2,2),None);
    assert_eq!(move_group([1,2,0],9,2),None);
}
