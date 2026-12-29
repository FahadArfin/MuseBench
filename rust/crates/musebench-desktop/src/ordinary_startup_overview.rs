use super::*;
include!("ordinary_startup_task_details.rs");

#[derive(Deserialize)]
struct Entry {
    #[serde(flatten)]
    row: chat_library::Row,
    mode: String,
    checkpoint: bool,
    #[serde(default)]
    side: bool,
}
#[derive(Deserialize)]
struct Page {
    id: String,
    name: String,
    root: String,
    repository: Option<String>,
    gitlab: Option<String>,
    lead: Option<chat_library::Row>,
    branch: Option<String>,
    scripts: Vec<(String, String)>,
    counts: [usize; 2],
    items: Vec<Entry>,
    start: usize,
    revision: String,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum HubTab {
    #[default]
    Chats,
    Agents,
    Files,
}

#[derive(Default)]
pub(super) struct Overview {
    keys: Option<composer::input::InputKeys>,
    pub(super) tab: HubTab,
    drafts: std::collections::BTreeMap<String, (Entity<gpui_kit::component::input::TextareaState>, Subscription)>,
    pub(super) project: String,
    generation: u64,
    page: Option<Page>,
    archived: bool,
    info_index: Option<usize>,
    pending: bool,
    scripts: bool,
    show_path: bool,
    pub(super) handoff: Option<(String,String,String)>,
    details_serial: u64,
    details: Option<TaskDetails>,
}
impl Overview {
    #[cfg(all(test,feature="standalone",debug_assertions))]
    pub(super) fn fixture_hub_input(&self)->Option<Entity<gpui_kit::component::input::TextareaState>> {
        self.drafts.get(&self.project).map(|(e,_)|e.clone())
    }
    pub(super) fn private_review(&self,cx:&App) -> bool {
        self.show_path || self.scripts || self.drafts.get(&self.project)
            .is_some_and(|(field,_)|!field.read(cx).value().is_empty())
    }
    #[cfg(all(test,feature="standalone"))]
    pub(super) fn fixture_lead_row(&self)->chat_library::Row {
        self.page.as_ref().unwrap().lead.clone().unwrap()
    }
    #[cfg(all(test,feature="standalone"))]
    pub(super) fn fixture_side_row(&self) -> Option<chat_library::Row> {
        let page=self.page.as_ref()?;
        assert_eq!(page.lead.as_ref()?.title,"Review the onboarding flow");
        page.items.iter().find(|entry|entry.side).map(|entry|entry.row.clone())
    }
    pub(super) fn ready(&self) -> bool {
        !self.pending && self.page.as_ref().is_some_and(|page| page.id == self.project)
    }
}

impl OrdinaryStartupView {
    pub(super) fn hub_request_matches(&self, project:&str, text:&str, cx:&App)->bool {
        self.overview.project == project && self.overview.drafts.get(project)
            .is_some_and(|(field,_)| field.read(cx).value().trim()==text)
    }
    pub(super) fn clear_hub_request(&mut self, project:&str, text:&str, w:&mut Window, cx:&mut Context<Self>) {
        if self.hub_request_matches(project,text,cx) {
            if let Some((field,_))=self.overview.drafts.get(project) {
                field.update(cx,|f,cx|f.set_value("",w,cx));
            }
        }
    }
    pub(super) fn pending_project_request(&self, cx: &App) -> Option<&str> {
        let (project, task, request) = self.overview.handoff.as_ref()?;
        let selected = self.selected.as_ref()?;
        if self.section != Section::Code || self.selected != self.saved.sidebar.active
            || &selected.project_id != project || selected.task_id.as_ref() != Some(task)
            || self.local_cli.connected_muse() || request.is_empty() || request.contains('\0')
            || self.overview.drafts.get(project)?.0.read(cx).value().trim() != request {
            return None;
        }
        Some(request)
    }

    pub(super) fn finish_project_request(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((project, _, _)) = self.overview.handoff.take() {
            if let Some((editor, _)) = self.overview.drafts.get(&project) {
                editor.update(cx, |field,cx| field.set_value("",w,cx));
            }
        }
    }

    #[cfg(all(test, feature="standalone"))]
    pub(super) fn fixture_first_request(&mut self, request:&str, w:&mut Window, cx:&mut Context<Self>) {
        let page=self.overview.page.as_ref().unwrap();
        assert!(page.lead.is_none());
        self.overview.drafts.get(&page.id).unwrap().0.update(cx,|field,cx|field.set_value(request,w,cx));
        self.start_hub_request(None,request.to_owned(),w,cx);
    }

    #[cfg(all(test, feature="standalone"))]
    pub(super) fn fixture_main_request(&mut self, request: &str, w: &mut Window, cx: &mut Context<Self>) {
        let page = self.overview.page.as_ref().unwrap();
        let row = page.lead.clone().unwrap();
        assert_eq!(row.title, "Review the onboarding flow");
        self.overview.drafts.get(&page.id).unwrap().0.update(cx, |field,cx| field.set_value(request,w,cx));
        self.start_hub_request(Some(&row),request.to_owned(),w,cx);
    }

    #[cfg(all(test, feature="standalone"))]
    pub(super) fn fixture_side_request(&mut self, request: &str, w: &mut Window, cx: &mut Context<Self>) {
        let page = self.overview.page.as_ref().unwrap();
        let row = page.lead.clone().unwrap();
        self.overview.drafts.get(&page.id).unwrap().0.update(cx, |field,cx| field.set_value(request,w,cx));
        assert!(self.navigate_local_section(Section::Code,w,cx));
        self.review_project_side_chat(row,request.into(),w,cx);
    }

    // Use the same revision-bound selection as the sidebar. Search results
    // carry message anchors, while project rows always open the whole chat.
    pub(super) fn open_hub_chat(&mut self, row:&chat_library::Row, w:&mut Window, cx:&mut Context<Self>) {
        if self.section != Section::Overview || self.overview.tab != HubTab::Chats
            || self.overview.project != row.project_id || row.archived || row.message_id.is_some()
            || !self.overview.ready() || self.chat_selection_busy() {return;}
        let Some(page)=self.overview.page.as_ref() else {return;};
        if page.lead.as_ref()!=Some(row) && !page.items.iter().any(|entry|&entry.row==row) {return;}
        self.navigate_saved(navigation::Action::Listed(Self::hub_target(row)),w,cx);
    }

    fn hub_target(row:&chat_library::Row) -> musebench_platform::ordinary_profile::SidebarChat {
        musebench_platform::ordinary_profile::SidebarChat {
            project_id:row.project_id.clone(), project_name:row.project_name.clone(), id:row.id.clone(),
            title:row.title.clone(), updated_at:row.updated_at.clone(), pinned:row.pinned,
        }
    }

    fn hub_target_in_use(&self, row:&chat_library::Row) -> bool {
        self.navigation_owners().iter().any(|owner| owner.active_binding()
            .is_none_or(|b| b.project==row.project_id && b.task==row.id))
    }

    fn submit_project_draft(&mut self, generation: u64, w: &mut Window, cx: &mut Context<Self>) {
        if !self.current_hub(generation) || self.overview.tab != HubTab::Chats
            || self.overview.archived || self.chat_selection_busy() || self.navigation.reviewing_navigation()
            || shortcuts::native_composition() { return; }
        let project = &self.overview.project;
        let Some((input, _)) = self.overview.drafts.get(project) else { return; };
        if input.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) { return; }
        let text = input.read(cx).value().trim().to_owned();
        if text.is_empty() || text.contains('\0') || text.encode_utf16().count() > 12000 { return; }
        self.navigate_saved(navigation::Action::ProjectPrompt(project.clone(), text), w, cx);
    }

    fn start_hub_request(&mut self, lead:Option<&chat_library::Row>, text:String, w:&mut Window, cx:&mut Context<Self>) {
        if self.chat_selection_busy() || self.navigation.reviewing_navigation()
            || text.is_empty() || !self.hub_request_matches(&self.overview.project,&text,cx) {return;}
        let Some(page)=self.overview.page.as_ref() else {return;};
        if self.section!=Section::Overview || !self.overview.ready() || self.overview.archived
            || page.id!=self.overview.project || page.lead.as_ref()!=lead {return;}
        let action=match lead {
            Some(row) if self.hub_target_in_use(row) => return,
            Some(row) => navigation::Action::MainRequest(Self::hub_target(row),text),
            None => navigation::Action::ProjectDraft(page.id.clone(),text),
        };
        self.navigate_saved(action,w,cx);
    }

    pub(super) fn toggle_hub_pin(&mut self,row:chat_library::Row,w:&mut Window,cx:&mut Context<Self>) {
        if self.section!=Section::Overview || self.overview.tab!=HubTab::Chats || !self.overview.ready()
            || self.overview.project!=row.project_id || row.archived {return;}
        let change=musebench_platform::ordinary_profile::SavedChatChange::Pin(!row.pinned);
        self.navigate_saved(navigation::Action::EditChat(row,change),w,cx);
    }

    pub(super) fn new_project_chat(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat_selection_busy() || self.closing || self.navigation.reviewing_navigation() {return;}
        self.navigate_saved(navigation::Action::ProjectDraft(id.to_owned(),String::new()),w,cx);
    }

    pub(super) fn open_project_overview(&mut self, project:String, w:&mut Window, cx:&mut Context<Self>) -> bool {
        if !self.navigate_local_section(Section::Overview,w,cx) { return false; }
        self.show_selected_hub(project, w, cx);
        true
    }
    pub(super) fn show_selected_hub(&mut self, project: String, w: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::{InputEvent, TextareaState};
        self.section = Section::Overview;
        self.overview.tab = HubTab::Chats;
        self.overview.drafts.retain(|_, (input, _)| !input.read(cx).value().is_empty());
        if self.overview.drafts.len() < 32 && !self.overview.drafts.contains_key(&project) {
            let editor = cx.new(|cx| TextareaState::new(w, cx).auto_grow(1, 5)
                .placeholder("What would you like to work on?"));
            let watch = cx.subscribe_in(&editor, w, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            });
            self.overview.drafts.insert(project.clone(), (editor, watch));
        }
        // Textarea consumes Enter before GPUI bubbles key-down. Use the same
        // window-scoped, composition-aware interception as a saved chat.
        self.overview.keys = self.overview.drafts.get(&project).map(|(input, _)| {
            composer::input::InputKeys::new(input, w, cx, |v, field, key, w, cx| {
                if v.section != Section::Overview || v.overview.tab != HubTab::Chats
                    || !v.overview.drafts.get(&v.overview.project).is_some_and(|(f, _)| f == field)
                    || !composer::input::submit_key(v, key) { return false; }
                v.submit_project_draft(v.overview.generation, w, cx);
                true
            })
        });
        self.overview.project=project;
        self.overview.show_path=false;
        self.overview.handoff=None;
        self.overview.scripts=false;
        self.read_overview(false,0,None,cx);
    }
    fn read_overview(&mut self, archived:bool, start:usize, expected:Option<String>, cx:&mut Context<Self>) {
        if self.section!=Section::Overview || self.closing { return; }
        self.overview.generation=self.overview.generation.wrapping_add(1);
        let serial=self.overview.generation;
        self.overview.archived=archived;
        self.overview.pending=true;
        self.overview.page=None;
        self.overview.info_index=None;
        self.overview.details=None;
        let project=self.overview.project.clone();
        let profile=self.saved.profile.clone();
        let job=cx.background_executor().spawn(async move {
            OrdinaryWorker::read_project_overview(profile,&project,archived,start,expected.as_deref(),
                Instant::now()+Duration::from_secs(6)).ok().flatten()
                .and_then(|value|serde_json::from_value::<Page>(value).ok())
                .filter(|p|p.id==project && p.lead.as_ref().is_none_or(|r| r.project_id == project && !r.archived)
                    && p.items.iter().all(|e|
                    e.row.project_id==project && e.row.archived==archived))
        });
        cx.spawn(async move |view,cx| {
            let page=job.await;
            let _=view.update(cx,|v,cx|{
                if serial!=v.overview.generation || v.section!=Section::Overview {return;}
                v.overview.page=page;
                v.overview.pending=false;
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn render_project_overview(&self,cx:&mut Context<Self>)->impl IntoElement {
        div().id("ordinary.project.overview").role(Role::Group).aria_label("Project overview")
            .flex_1().min_h_0().w_full().overflow_y_scroll()
            .child(div().w_full().px_5().py_4().flex().justify_center().child(self.hub_content(cx)))
    }

    fn current_hub(&self, generation: u64) -> bool {
        self.section == Section::Overview && !self.closing && self.overview.ready()
            && self.overview.generation == generation
    }

    fn hub_content(&self, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::{Icon, input::Textarea};
        let data=&self.overview;
        let switching=self.chat_selection_busy() || data.pending;
        let retained=!self.navigation_owners().is_empty();
        let busy=self.busy() || data.pending;
        let archived=data.archived;
        let generation=data.generation;
        let muted=cx.theme().muted_foreground;
        let border=cx.theme().border;
        let accent=cx.theme().primary;
        let mut panel=div().w_full().max_w(px(830.)).min_w_0().flex().flex_col().gap_4()
            .child(div().flex().items_center().justify_between()
                .child(Button::new("ordinary.overview.projects").ghost().icon(ShellIcon::ChevronLeft).label("All projects")
                    .on_activate(self.busy(),cx.listener(|v,_,w,cx|{v.show_sidebar_projects(w,cx);})))
            );
        let Some(page)=&data.page else {
            return panel.child(if data.pending {"Loading project…"} else {"Reopen this project from the sidebar to try again."});
        };
        let name=page.name.strip_suffix(" · tutorial").unwrap_or(&page.name).to_owned();
        panel=panel.child(div().flex().items_center().gap_3().min_w_0().w_full()
            .child(div().size(px(48.)).flex_none().flex().items_center().justify_center()
                .bg(accent.opacity(0.12)).rounded_xl()
                .child(Icon::new(ShellIcon::FolderOpen).size(px(24.)).text_color(accent)))
            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                .child(div().id("ordinary.overview.name").role(Role::Heading).aria_label(name.clone())
                    .text_size(px(26.)).font_weight(FontWeight::SEMIBOLD).truncate().child(name))
                .children(page.branch.as_ref().filter(|b| !b.is_empty()).map(|branch|
                    div().text_sm().text_color(muted).truncate().child(branch.clone())))));
        let mut nav=div().flex().items_center().gap_1().flex_wrap().pb_2().border_b_1().border_color(border);
        for (tab,key,label) in [(HubTab::Chats,"chats","Chats"),(HubTab::Agents,"agents","Agents"),(HubTab::Files,"files","Files & apps")] {
            nav=nav.child(Button::new(SharedString::from(format!("ordinary.overview.tab.{key}")))
                .ghost().rounded_full().px_3()
                .icon(match tab {HubTab::Chats=>ShellIcon::MessageSquare,HubTab::Agents=>ShellIcon::Layers,HubTab::Files=>ShellIcon::FolderOpen})
                .label(label).selected(data.tab==tab)
                .on_activate(self.project_apps_private(),cx.listener(move|v,_,_,cx|{
                    if v.current_hub(generation) && !v.project_apps_private() {
                        v.overview.tab=tab;
                        cx.notify();
                    }
                })));
        }
        panel=panel.child(nav);
        if data.tab==HubTab::Agents {return panel.child(self.project_agent_panel(&page.id,cx));}
        let bound=self.selected==self.saved.sidebar.active && self.selected.as_ref().is_some_and(|s|s.project_id==page.id);
        if data.tab==HubTab::Files {
            let mut files=div().flex().flex_col().gap_3().p_4().rounded_xl().border_1().border_color(border)
                .child(div().flex().items_center().gap_2()
                    .child(Icon::new(ShellIcon::FolderOpen).text_color(accent))
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(format!("{} · Project folder",page.name)))
                    .child(Button::new("ordinary.overview.path").ghost().label(if data.show_path {"Hide path"}else{"Show path"})
                        .on_activate(false,cx.listener(move|v,_,_,cx|{
                            if v.current_hub(generation) {v.overview.show_path=!v.overview.show_path;cx.notify();}
                        }))));
            if data.show_path {files=files.child(div().text_sm().text_color(muted).child(page.root.clone()));}
            if bound {
                files=files.child(div().flex().items_center().child(self.project_app_controls(busy,cx)));
                if self.selected.as_ref().is_some_and(|s|s.task_id.is_some()) && !self.project_apps_private() {
                    let mut actions=div().flex().flex_wrap().gap_2();
                    for (key,label) in [("files","Browse documents"),("git","Git & worktrees"),("actions","Project actions")] {
                        let owner=self.selected.clone();
                        actions=actions.child(Button::new(SharedString::from(format!("ordinary.overview.{key}")))
                            .ghost().outline().rounded_full()
                            .icon(match key {"files"=>ShellIcon::Search,"git"=>ShellIcon::FileDiff,_=>ShellIcon::Terminal}).label(label)
                            .on_activate(busy,cx.listener(move |v,_,w,cx|{
                                if !v.current_hub(generation) || v.overview.tab!=HubTab::Files
                                    || v.selected!=owner || v.saved.sidebar.active!=owner
                                    || !v.navigate_local_section(Section::Code,w,cx) {return;}
                                v.chat_tools_expanded=true;
                                match key {
                                    "files"=>v.open_project_documents(w,cx),
                                    "git"=>v.load_managed_worktrees(w,cx),
                                    _=>v.load_named_actions(None,w,cx),
                                }
                            })));
                    }
                    files=files.child(actions);
                }
            } else {
                let target=page.id.clone();
                files=files.child(Button::new("ordinary.overview.activate").label("Select this project to open files")
                    .on_activate(busy,cx.listener(move|v,_,w,cx|{
                        if v.current_hub(generation) {v.navigate_saved(navigation::Action::Project(target.clone()),w,cx);}
                    })));
            }
            panel=panel.child(files);
            let mut code=div().flex().flex_col().gap_2().p_4().rounded_xl().border_1().border_color(border)
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Source control"));
            if let Some(branch)=&page.branch {code=code.child(format!("Branch · {branch}"));}
            let remote=page.repository.as_ref().map(|r|("GitHub","github.com",r))
                .or_else(||page.gitlab.as_ref().map(|r|("GitLab","gitlab.com",r)));
            if let Some((provider,host,repo))=remote {
                let url=format!("https://{host}/{repo}");
                code=code.child(Button::new("ordinary.overview.repository").ghost().label(format!("Open {repo} on {provider} ↗"))
                    .on_activate(busy,cx.listener(move |v,_,_,cx|{
                        if v.current_hub(generation) && v.overview.tab==HubTab::Files {cx.open_url(&url);}
                    })));
            }
            if page.branch.is_some() || page.repository.is_some() || remote.is_some(){panel=panel.child(code);}
            if !page.scripts.is_empty() {
                let verb=if data.scripts {"Hide"}else{"Show"};
                panel=panel.child(Button::new("ordinary.overview.scripts").ghost()
                    .label(format!("{verb} project commands ({})",page.scripts.len()))
                    .on_activate(false,cx.listener(move |v,_,_,cx|{
                        if v.current_hub(generation) {v.overview.scripts=!v.overview.scripts;cx.notify();}
                    })));
                if data.scripts {
                    for (key,command) in &page.scripts {
                        panel=panel.child(div().flex_shrink_0().text_sm().child(format!("{key}   {command}")));
                    }
                }
            }
            return panel;
        }

        if !archived {
            if let Some((input,_))=data.drafts.get(&page.id) {
                let text=input.read(cx).value().trim().to_owned();
                let invalid=text.contains('\0') || text.encode_utf16().count()>12000;
                let editor=input.clone();
                let blocked = switching || invalid || text.is_empty() || self.navigation.reviewing_navigation();
                let mut tools=div().flex().items_center().gap_1().min_w_0();
                if let Some(target) = page.lead.clone() {
                    use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
                    let view = cx.entity().downgrade();
                    let in_use = self.hub_target_in_use(&target);
                    let more = Button::new("ordinary.overview.more").ghost().icon(ShellIcon::Plus)
                        .rounded_full().w(px(32.)).h(px(32.)).accessibility_label("Chat options")
                        .tooltip("More ways to use this draft")
                        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                            for (side, title) in [(false, "Continue main chat"), (true, "New side chat")] {
                                let view = view.clone();
                                let target = target.clone();
                                let text = text.clone();
                                let editor = editor.clone();
                                menu = menu.item(PopupMenuItem::new(title)
                                    .disabled(blocked || (!side && in_use))
                                    .on_click(move |_, w, cx| {
                                        let _ = view.update(cx, |v, cx| {
                                            if blocked || !v.current_hub(generation) || v.overview.tab != HubTab::Chats
                                                || v.overview.archived || v.chat_selection_busy() || v.navigation.reviewing_navigation()
                                                || editor.read(cx).value().trim() != text
                                                || editor.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) { return; }
                                            if !side {
                                                v.start_hub_request(Some(&target), text.clone(), w, cx);
                                            } else if !v.navigation.side_text.read(cx).value().is_empty() {
                                                v.status = "Finish your existing side chat draft first.".into();
                                                cx.notify();
                                            } else if v.navigate_local_section(Section::Code, w, cx) {
                                                v.review_project_side_chat(target.clone(), text.clone(), w, cx);
                                            }
                                        });
                                    }));
                            }
                            menu
                        });
                    tools = tools.child(more);
                }
                let submit=Button::new("ordinary.overview.start").primary().icon(ShellIcon::ArrowUp)
                    .rounded(px(18.)).w(px(34.)).h(px(34.)).flex_none()
                    .accessibility_label("Send in a new chat").tooltip("Send in a new chat")
                    .on_activate(blocked, cx.listener(move |v,_,w,cx| v.submit_project_draft(generation,w,cx)));
                let editor = data.keys.as_ref().map_or_else(div, composer::input::InputKeys::container);
                panel=panel.child(editor.flex().flex_col().gap_1().px_3().pt_3().pb_2()
                    .rounded(px(20.)).bg(cx.theme().muted).border_1().border_color(border)
                    .child(Textarea::new(input).appearance(false).bordered(false)
                        .aria_label("Project request").disabled(switching))
                    .child(tools.child(div().flex_1())
                        .children(self.navigation.creating_chat.then(|| div()
                            .id("ordinary.overview.creating").role(Role::Status).aria_label("Creating chat")
                            .mr_2().child(interaction_motion::working(true, cx))))
                        .child(submit)));
                if invalid {
                    let hint = "Use up to 12,000 characters without null characters.";
                    panel=panel.child(div().text_sm().text_color(muted).child(hint));
                }
            } else {
                panel=panel.child(div().text_sm().text_color(muted).child("Open a chat to continue, or clear a request in another project to free a draft slot."));
            }
        }
        let mut heading=div().flex().items_center().justify_between().gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(if archived {"Archived chats"} else {"Recent chats"}));
        if archived || page.counts[1]>0 {
            let rev=page.revision.clone();
            let (id,label)=if archived {("ordinary.overview.active","Back to recent")}
                else {("ordinary.overview.archived","View archive")};
            heading=heading.child(Button::new(id).ghost().compact().label(label)
                .on_activate(switching,cx.listener(move|v,_,_,cx|{
                    if v.current_hub(generation) && v.overview.tab==HubTab::Chats {
                        v.read_overview(!archived,0,Some(rev.clone()),cx);
                    }
                })));
        }
        panel=panel.child(heading);
        if archived {
            panel=panel.child(div().text_sm().text_color(muted)
                .child("Chats may be cleared after 30 days. Restore a chat from its options."));
        }
        let total=page.counts[archived as usize];
        if total==0 {return panel.child(if archived {"No archived chats."}else{"Start a chat in this project to see it here."});}
        let end=page.start+page.items.len();
        let mut pager=div().flex().flex_wrap().gap_2().child(format!("{}–{end} of {total}",page.start+1));
        for (id,name,start,locked) in [
            ("ordinary.overview.prev","Previous chats",page.start.saturating_sub(48),page.start==0),
            ("ordinary.overview.next","Next chats",end,end==total),
        ] {
            let revision=page.revision.clone();
            pager=pager.child(Button::new(id).label(name).on_activate(switching||locked,cx.listener(move|v,_,_,cx|{
                if generation==v.overview.generation {v.read_overview(archived,start,Some(revision.clone()),cx);}
            })));
        }
        if total>48 {panel=panel.child(pager);}
        let mut list=div().flex().flex_col().gap_1();
        for (i,entry) in page.items.iter().enumerate() {
            let row=entry.row.clone();
            let mode=match entry.mode.as_str() {"manual"=>"Manual workspace","demo"=>"Sample chat","muse"=>"Muse",_=>"Chat"};
            let date=row.updated_at.split('T').next().unwrap_or_default();
            let role=if entry.side {"Side chat · "} else if page.lead.as_ref().is_some_and(|r|r.id==row.id) {"Main · "} else {""};
            let caption=format!("{role}{mode} · {date}{}{}",if row.pinned {" · Pinned"}else{""},
                if entry.checkpoint {" · Checkpoint saved"}else{""});
            let mut item=div().flex_shrink_0().flex().items_center().min_w_0().gap_1().py_1();
            if archived {item=item.child(div().flex_1().min_w_0().truncate().child(row.title.clone()));} else {
                let target=row.clone();
                item=item.child(Button::new(("ordinary.overview.open",i)).ghost().flex_1().min_w_0().accessibility_label(row.title.clone())
                    .child(div().flex().w_full().min_w_0().items_center().gap_2()
                        .child(div().min_w_0().truncate().child(row.title.clone())))
                    .on_activate(switching,cx.listener(move |v,_,w,cx|{
                        if v.current_hub(generation) {v.open_hub_chat(&target,w,cx);}
                    })));
            }
            let details=data.details.as_ref().filter(|d| d.index==i && d.window==self.saved.generation);
            let info_open = data.info_index == Some(i);
            if !archived && (row.pinned || info_open) {
                let pin_target = row.clone();
                let label = if row.pinned {"Unpin chat"} else {"Pin chat"};
                item=item.child(Button::new(("ordinary.overview.pin",i)).ghost().selected(row.pinned)
                    .icon(ShellIcon::Pin).tooltip(label).accessibility_label(format!("{label} · {}",row.title))
                    .on_activate(busy || retained,cx.listener(move|v,_,w,cx|{
                        if v.current_hub(generation) {v.toggle_hub_pin(pin_target.clone(),w,cx);}
                    })));
            }
            item=item.child(Button::new(("ordinary.overview.details",i))
                .ghost().icon(if info_open {ShellIcon::X} else {ShellIcon::Info})
                .tooltip(if info_open {"Close info".to_owned()} else {caption.clone()})
                .accessibility_label(format!("{} info for {}", if info_open {"Close"} else {"Show"}, row.title))
                .on_activate(false,cx.listener(move|v,_,_,cx|{
                    if !v.current_hub(generation) { return; }
                    v.overview.info_index = (!info_open).then_some(i);
                    v.overview.details = None;
                    v.overview.details_serial = v.overview.details_serial.wrapping_add(1);
                    cx.notify();
                })));
            list=list.child(item.child(Button::new(("ordinary.overview.options",i))
                .ghost().label("•••").tooltip("Chat options").accessibility_label(format!("Chat options for {}",row.title))
                .on_activate(busy,cx.listener(move|v,_,w,cx|{
                    if v.section==Section::Overview && generation==v.overview.generation
                        && v.navigate_local_section(Section::Code,w,cx) {
                        v.chat_library.show_row(row.clone(),w,cx);
                        cx.notify();
                    }
                }))));
            if info_open {
                let mut info = div().flex().flex_col().gap_2().rounded_xl().p_3().bg(cx.theme().muted.opacity(0.5));
                let mut summary = div().flex().items_center().justify_between()
                    .child(div().text_sm().text_color(muted).child(caption));
                if details.is_none() {
                    summary = summary.child(Button::new(("ordinary.overview.more-details",i))
                        .ghost().compact().label("More details").on_activate(busy,cx.listener(move |v,_,_,cx|{
                            if v.overview.info_index == Some(i) {
                                v.read_saved_details(generation,i,"runtime",0,None,cx);
                            }
                        })));
                }
                info = info.child(summary);
                if let Some(details) = details { info = info.child(self.render_saved_details(details,cx)); }
                list = list.child(info);
            }
        }
        panel.child(list)
    }
}
