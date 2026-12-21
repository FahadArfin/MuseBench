use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};

#[derive(Deserialize)]
pub(super) struct Folder {
    pub(super) id: String,
    name: String,
    count: usize,
}
impl Folder {
    pub(super) fn label(&self) -> String {
        let name = self.name.strip_suffix(" · tutorial").unwrap_or(&self.name);
        let unit = if self.count == 1 { "active chat" } else { "active chats" };
        format!("{name} · {} {unit}", self.count)
    }
}
#[derive(Deserialize)]
struct Recent {
    id: String,
    title: String,
    project: String,
    name: String,
    updated: String,
}
#[derive(Deserialize)]
pub(super) struct Page {
    pub(super) projects: Vec<Folder>,
    recent: Vec<Recent>,
    pub(super) start: usize,
    pub(super) total: usize,
    pub(super) revision: String,
}
impl Page {
    pub(super) const SIZE: usize = 48;

    pub(super) fn read(
        profile: Arc<OrdinaryProfile>, query: &str, start: usize, expected: Option<&str>,
    ) -> Option<Self> {
        OrdinaryWorker::read_code_destinations(profile, query, start, expected,
            Instant::now() + Duration::from_secs(6)).ok().flatten()
            .and_then(|result| serde_json::from_value::<Self>(result).ok())
            .filter(|page| page.start == start && page.projects.len() <= Self::SIZE
                && page.projects.len() == page.total.saturating_sub(start).min(Self::SIZE)
                && (start == 0 || start < page.total)
                && expected.is_none_or(|revision| revision == page.revision))
    }
}
pub(super) struct Directory {
    pub(super) welcome: welcome::Choice,
    page: Option<Page>,
    query: Entity<InputState>,
    _watch: Subscription,
    generation: u64,
    pending: bool,
    search: Option<Task<()>>,
    notice: String,
}
impl Directory {
    pub(super) fn recent_position(&self, project:&str) -> Option<usize> {
        self.page.as_ref()?.recent.iter().position(|row| row.project==project)
    }

    pub(super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| InputState::new(w, cx)
            .placeholder("Find a project").validate(|s, _| s.encode_utf16().count() <= 200));
        let watch = cx.subscribe_in(&query, w, |v, _, event, _, cx| {
            if !matches!(event, InputEvent::Change) || v.section != Section::Projects { return; }
            v.destinations.generation = v.destinations.generation.wrapping_add(1);
            let serial = v.destinations.generation;
            v.destinations.page = None;
            v.destinations.pending = true;
            v.destinations.search = Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(Duration::from_millis(180)).await;
                let _ = view.update(cx, |v, cx| {
                    if v.section == Section::Projects && serial == v.destinations.generation {
                        v.read_code_directory(0, None, cx);
                    }
                });
            }));
            cx.notify();
        });
        Self { welcome: Default::default(), query, _watch: watch, generation: 0, pending: false, page: None,
            search: None, notice: String::new() }
    }
}
impl OrdinaryStartupView {
    pub(super) fn code_home_button(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let section = self.section;
        let label = match section {
            Section::Home => "Back to Code",
            Section::Projects | Section::Overview | Section::Imports => "Code home",
            _ => "Home",
        };
        Button::new("ordinary.home.toggle").ghost().icon(ShellIcon::House)
            .selected(section == Section::Home).label(label)
            .on_activate(busy, cx.listener(move |v, _, w, cx| {
                let target = if section == Section::Home { Section::Code } else { Section::Home };
                v.navigate_local_section(target, w, cx);
            }))
    }
    pub(super) fn read_code_directory(&mut self, start: usize, expected: Option<String>, cx: &mut Context<Self>) {
        let target = self.section;
        if !matches!(target, Section::Projects | Section::Home) { return; }
        let directory = &mut self.destinations;
        directory.generation = directory.generation.wrapping_add(1);
        let serial = directory.generation;
        directory.pending = true;
        directory.notice.clear();
        directory.page = None;
        let query = if target == Section::Projects {
            directory.query.read(cx).value().to_string()
        } else { String::new() };
        let profile = self.saved.profile.clone();
        let job = cx.background_executor().spawn(async move {
            Page::read(profile, &query, start, expected.as_deref())
        });
        cx.spawn(async move |view, cx| {
            let page = job.await;
            let _ = view.update(cx, |v, cx| {
                if serial != v.destinations.generation || v.section != target { return; }
                v.destinations.pending = false;
                if page.is_none() {
                    v.destinations.notice = "The project list changed or could not be read. Refresh to load it again.".into();
                }
                v.destinations.page = page;
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn render_code_directory(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::{
            assets::IconName,
            component::{button::ButtonVariants, Icon},
        };

        let home = self.section == Section::Home;
        let busy = self.busy();
        let source = &self.destinations;
        let heading = if home { "Welcome to Muse Code" } else { "Projects" };
        let subtitle = if home {
            "Pick up where you left off, or start something new."
        } else {
            "Your folders, chats, and work in one place."
        };

        let new_chat = Button::new("ordinary.home.new-chat")
            .icon(Icon::new(IconName::MessageSquarePlus)).label("New chat")
            .on_activate(busy || self.selected.is_none(), cx.listener(|v, _, w, cx| {
                if v.navigate_local_section(Section::Code, w, cx) {
                    v.navigation.show_new_chat(w, cx);
                }
            }));
        let create = Button::new("ordinary.home.create-project")
            .icon(Icon::new(IconName::FolderPlus)).label("Create project")
            .on_activate(busy, cx.listener(|v, _, w, cx| {
                if v.navigate_local_section(Section::Code, w, cx) {
                    v.navigation.show_new_project(w, cx);
                }
            }));
        let (primary, secondary) = if home && self.selected.is_some() {
            (new_chat.primary(), create.ghost())
        } else {
            (create.primary(), new_chat.ghost())
        };
        let mut actions = div().w_full().flex().flex_wrap().items_center().gap_2()
            .child(primary).child(secondary);
        if home && source.page.is_none() {
            actions = actions.child(Button::new("ordinary.home.projects").ghost()
                .icon(Icon::new(IconName::FolderOpen)).label("All projects")
                .on_activate(busy, cx.listener(|v, _, w, cx| {
                    v.navigate_local_section(Section::Projects, w, cx);
                })));
        }
        actions = actions
            .child(Button::new("ordinary.home.open-project").ghost()
                .icon(Icon::new(IconName::FolderOpen)).label("Open existing project folder…")
                .on_activate(busy, cx.listener(|v, _, w, cx| v.pick_project_input(false, w, cx))))
            .child(Button::new("ordinary.home.imports").ghost()
                .icon(Icon::new(IconName::Upload)).label("Imported chats")
                .on_activate(busy, cx.listener(|v, _, w, cx| {
                    v.navigate_local_section(Section::Imports, w, cx);
                })))
            .child(Button::new("ordinary.home.refresh").ghost()
                .icon(Icon::new(IconName::RefreshCw)).label("Refresh list")
                .on_activate(busy || source.pending, cx.listener(|v, _, _, cx| {
                    v.read_code_directory(0, None, cx)
                })));

        let header = div().w_full().rounded(px(18.)).border_1()
            .border_color(cx.theme().border).bg(cx.theme().muted)
            .flex().flex_col().gap_4().p_4()
            .child(div().flex().items_center().gap_3()
                .child(div().size(px(42.)).flex_none().rounded_xl().bg(cx.theme().background)
                    .border_1().border_color(cx.theme().border).flex().items_center().justify_center()
                    .child(Icon::new(if home { IconName::House } else { IconName::FolderOpen })
                        .size(px(22.)).text_color(cx.theme().primary)))
                .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                    .child(div().id("ordinary.home.heading").role(Role::Heading)
                        .text_2xl().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground).child(heading))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(subtitle))))
            .child(actions);
        let mut body = div().w_full().max_w(px(820.)).min_w_0()
            .flex().flex_col().gap_6()
            .child(header);

        if !home {
            body = body.child(div().w_full().max_w(px(420.)).flex().flex_col().gap_2()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM)
                    .text_color(cx.theme().foreground).child("Search projects"))
                .child(Input::new(&source.query).aria_label("Find a project")));
        }

        let Some(page) = source.page.as_ref() else {
            let msg = if source.pending { "Loading projects…" } else if source.notice.is_empty() {
                "Projects are unavailable. Refresh to try again."
            } else { source.notice.as_str() }.to_owned();
            body = body.child(div().id("ordinary.home.loading").role(Role::Status)
                .aria_label(msg.clone()).text_sm().text_color(cx.theme().muted_foreground)
                .py_4().child(msg));
            return div().id(if home { "ordinary.home" } else { "ordinary.all-projects" })
                .role(Role::Group).aria_label(heading).min_h_0().flex_1().overflow_y_scroll()
                .child(div().w_full().flex().justify_center().px_4().py_8().child(body));
        };

        if home {
            let mut recents = div().flex().flex_col().gap_3()
                .child(div().id("ordinary.home.recent").role(Role::Heading)
                    .text_base().font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground).child("Recent chats"));
            let mut list = div().w_full().rounded_xl().border_1().border_color(cx.theme().border)
                .bg(cx.theme().background).p_1().flex().flex_col();
            if page.recent.is_empty() {
                list = list.child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .px_3().py_4().child("Your recent chats will appear here."));
            }
            for (index, row) in page.recent.iter().enumerate() {
                if index > 0 {
                    list = list.child(div().mx_3().h(px(1.)).bg(cx.theme().border));
                }
                let project = row.project.clone();
                let task = row.id.clone();
                let date = row.updated.split('T').next().unwrap_or_default();
                let detail = if date.is_empty() { row.name.clone() } else { format!("{} · {date}", row.name) };
                let content = div().w_full().min_w_0().flex().items_center().gap_3()
                    .child(div().size(px(34.)).flex_none().rounded_md()
                        .bg(cx.theme().muted).flex().items_center().justify_center()
                        .child(Icon::new(IconName::MessageSquare).size(px(17.))
                            .text_color(cx.theme().muted_foreground)))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                        .child(div().text_sm().text_color(cx.theme().foreground)
                            .overflow_hidden().whitespace_nowrap().text_ellipsis().child(row.title.clone()))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground)
                            .overflow_hidden().whitespace_nowrap().text_ellipsis().child(detail)))
                    .child(Icon::new(IconName::ChevronRight).size(px(16.)).flex_none()
                        .text_color(cx.theme().muted_foreground));
                list = list.child(Button::new(SharedString::from(format!("ordinary.home.chat.{task}")))
                    .ghost().w_full().h(px(62.)).px_3().rounded_lg()
                    .accessibility_label(format!("{} · {}", row.title, row.name))
                    .child(content)
                    .on_activate(busy, cx.listener(move |v, _, w, cx| {
                        v.navigate_saved(navigation::Action::Task(project.clone(), task.clone()), w, cx);
                    })));
            }
            body = body.child(recents.child(list));
        }

        let label = format!("Your projects · {}", page.total);
        let mut section_heading = div().flex().flex_wrap().items_center().justify_between().gap_2()
            .child(div().id("ordinary.home.folders").role(Role::Heading)
                .text_base().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground).child(label));
        if home {
            section_heading = section_heading.child(Button::new("ordinary.home.projects")
                .link().label("All projects").icon(Icon::new(IconName::ArrowUpRight))
                .on_activate(busy, cx.listener(|v, _, w, cx| {
                    v.navigate_local_section(Section::Projects, w, cx);
                })));
        }
        body = body.child(section_heading);
        if page.total == 0 {
            let searching = !home && !source.query.read(cx).value().trim().is_empty();
            let empty = div().w_full().rounded_xl().border_1().border_color(cx.theme().border)
                .flex().flex_col().items_center().gap_3().py_8().px_4()
                .child(div().size(px(54.)).rounded_xl().bg(cx.theme().muted)
                    .flex().items_center().justify_center()
                    .child(Icon::new(IconName::FolderOpen).size(px(26.))
                        .text_color(cx.theme().muted_foreground)))
                .child(div().text_base().child(if searching { "No matching projects" } else { "Start with a project" }))
                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child(if searching { "Try a different project name." } else {
                        "Create a project to give your work a home in Muse Code."
                    }));
            return div().id(if home { "ordinary.home" } else { "ordinary.all-projects" })
                .role(Role::Group).aria_label(heading).min_h_0().flex_1().overflow_y_scroll()
                .child(div().w_full().flex().justify_center().px_4().py_8().child(body.child(empty)));
        }

        let mut grid = div().w_full().flex().flex_wrap().gap_3();
        for project in page.projects.iter().take(if home { 6 } else { Page::SIZE }) {
            let id = project.id.clone();
            let name = project.name.strip_suffix(" · tutorial").unwrap_or(&project.name).to_owned();
            let count = project.count;
            let count_label = format!("{count} active {}", if count == 1 { "chat" } else { "chats" });
            let card = div().w_full().min_w_0().flex().flex_col().justify_between().gap_3()
                .child(div().w_full().flex().items_center().justify_between()
                    .child(div().size(px(38.)).rounded_xl().bg(cx.theme().muted)
                        .flex().items_center().justify_center()
                        .child(Icon::new(IconName::FolderOpen).size(px(22.))
                            .text_color(cx.theme().primary)))
                    .child(Icon::new(IconName::ChevronRight).size(px(16.))
                        .text_color(cx.theme().muted_foreground)))
                .child(div().w_full().min_w_0().flex().flex_col().gap_1()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground).overflow_hidden()
                        .whitespace_nowrap().text_ellipsis().child(name.clone()))
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(count_label.clone())));
            grid = grid.child(Button::new(SharedString::from(format!("ordinary.home.folder.{id}")))
                .ghost().outline().border_color(cx.theme().border).rounded(px(12.)).flex_basis(px(230.)).flex_grow_1()
                .flex_shrink_1().min_w_0().max_w(px(340.)).h(px(116.)).p_3()
                .accessibility_label(format!("{name} · {count_label}"))
                .child(card)
                .on_activate(busy, cx.listener(move |v, _, w, cx| {
                    v.open_project_overview(id.clone(), w, cx);
                })));
        }
        body = body.child(grid);
        if !home && (page.start > 0 || page.projects.len() < page.total) {
            let end = page.start + page.projects.len();
            let mut pager = div().flex().flex_wrap().items_center().gap_2()
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(format!("{}–{end} of {}", page.start + 1, page.total)));
            for (id, label, at, disabled) in [
                ("ordinary.home.earlier", "Previous projects", page.start.saturating_sub(Page::SIZE), page.start == 0),
                ("ordinary.home.later", "Next projects", end, end == page.total),
            ] {
                let revision = page.revision.clone();
                pager = pager.child(Button::new(id).outline().label(label).on_activate(busy || disabled,
                    cx.listener(move |v, _, _, cx| v.read_code_directory(at, Some(revision.clone()), cx))));
            }
            body = body.child(pager);
        }
        div().id(if home { "ordinary.home" } else { "ordinary.all-projects" })
            .role(Role::Group).aria_label(heading).min_h_0().flex_1().overflow_y_scroll()
            .child(div().w_full().flex().justify_center().px_4().py_8().child(body))
    }
}
