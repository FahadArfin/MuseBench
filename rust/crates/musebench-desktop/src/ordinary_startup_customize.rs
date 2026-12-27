use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use musebench_platform::ordinary_profile::{ColdComposerError, SavedCustomize, SavedSkills};
use std::sync::OnceLock;

#[path = "ordinary_extension_directory.rs"]
mod directory;
#[path = "ordinary_customize_hooks.rs"]
mod hooks;
#[path = "ordinary_customize_servers.rs"]
mod servers;
#[path = "ordinary_customize_plugins.rs"]
mod plugins;
#[path = "ordinary_customize_inspect.rs"]
mod inspect;
#[path = "ordinary_customize_plugin_manage.rs"]
mod manage;
#[path = "ordinary_customize_instructions.rs"]
mod instructions;
#[path = "ordinary_customize_project_mcp.rs"]
mod project_mcp;
#[path = "ordinary_customize_discovery.rs"]
mod discovery;

#[derive(serde::Deserialize)]
struct Entry {
    id: String,
    kind: String,
    title: String,
    description: String,
    summary: String,
    publisher: String,
    category: String,
    tags: Vec<String>,
    compatibility: String,
    setup: String,
}
fn display_title(entry: &Entry) -> String {
    match entry.title.as_str() {
        "playwright" => return "Playwright".into(),
        "aspnet-core" => return "ASP.NET Core".into(),
        "winui-app" => return "WinUI App".into(),
        "pdf" | "docx" | "pptx" | "xlsx" => return entry.title.to_uppercase(),
        _ => {}
    }
    if !entry.title.contains('-') || entry.title.contains(' ') {
        return entry.title.clone();
    }
    entry.title.split('-').map(|word| match word {
        "pr" | "mcp" | "ci" | "pdf" | "api" | "md" => word.to_uppercase(),
        "gh" => "GitHub".into(),
        "swiftui" => "SwiftUI".into(),
        _ => {
            let mut chars = word.chars();
            chars.next().map(|c| format!("{}{}", c.to_uppercase(), chars.as_str())).unwrap_or_default()
        }
    }).collect::<Vec<_>>().join(" ")
}

fn extension_icon(entry: &Entry) -> ShellIcon {
    match entry.category.as_str() {
        "developer-tools" => ShellIcon::CodeXml,
        "quality" => ShellIcon::ListChecks,
        "design" => ShellIcon::Palette,
        "research" => ShellIcon::Search,
        "data" => ShellIcon::ChartColumn,
        "cloud" => ShellIcon::Globe,
        "documents" => ShellIcon::NotebookPen,
        "ai" => ShellIcon::Sparkles,
        _ if entry.title.contains("review") => ShellIcon::FileDiff,
        _ if entry.title.contains("commit") => ShellIcon::GitFork,
        _ if entry.kind == "hooks" => ShellIcon::Webhook,
        _ if entry.kind == "connectors" => ShellIcon::Plug,
        _ if entry.kind == "mcp" => ShellIcon::Server,
        _ if entry.kind == "skills" => ShellIcon::Lightbulb,
        _ => ShellIcon::Puzzle,
    }
}

fn catalog() -> &'static [Entry] {
    static ROWS: OnceLock<Vec<Entry>> = OnceLock::new();
    ROWS.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/customize-recommended.json"))
            .expect("app-owned recommended directory")
    })
}
fn results(kind: &str, query: &str) -> Vec<&'static Entry> {
    let needle = query.trim().to_lowercase();
    catalog()
        .iter()
        .filter(|v| {
            v.kind == kind
                && (v.title.replace('-', " ").to_lowercase().contains(&needle) || [
                    v.title.as_str(),
                    &v.description,
                    &v.summary,
                    &v.publisher,
                    &v.category,
                ]
                .into_iter()
                .chain(v.tags.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
                .contains(&needle))
        })
        .collect()
}
fn recommendation_visible(kind: &str, query: &str, topic: &str, offset: usize, id: &str) -> bool {
    directory::filtered(kind, query, topic).into_iter().skip(offset).take(30).any(|entry| entry.id == id)
}

// A page click is valid only for the exact rendered query and offset.
fn recommendation_page_step(expected_kind: &str, current_kind: &str, expected_query: &str,
    current_query: &str, expected_offset: usize, current_offset: usize, total: usize, forward: bool) -> Option<usize> {
    if expected_kind != current_kind || expected_query != current_query || expected_offset != current_offset
        || current_offset % 30 != 0 || current_offset >= total { return None; }
    if forward { let next = current_offset.checked_add(30)?; (next < total).then_some(next) }
    else { (current_offset > 0).then(|| current_offset.saturating_sub(30)) }
}

// Only search metadata already available to the local inventory view.
// Persisted approvals, hidden configuration and recommended entries are separate.
fn installed_match(needle: &str, fields: &[&str]) -> bool {
    needle.is_empty() || fields.join(" ").to_lowercase().contains(needle)
}

pub(super) struct Customize {
    reset_query: bool,
    shown: bool,
    show_sources: bool,
    topic: &'static str,
    kind: &'static str,
    query: Entity<InputState>,
    _watch: Subscription,
    offset: usize,
    details: Option<String>,
    skills: Option<SavedSkills>,
    skills_editor: cli::SkillsEditor,
    servers: servers::Pane,
    mcp_auth_uncertain: std::collections::BTreeSet<String>,
    plugins: plugins::Pane,
    instructions: instructions::Pane,
    project_mcp: project_mcp::Pane,
    discovery: discovery::Pane,
    plugin_decision: inspect::DecisionPane,
    manage: manage::Pane,
    inspection: Option<musebench_platform::ordinary_profile::CliPluginInspection>,
    inspection_offset: usize,
    inspection_warnings: bool,
    skill_offset: usize,
    installed_query: Entity<InputState>,
    _installed_watch: Subscription,
    server_match_offset: usize,
    attempt: u64,
    pending_customize_owner: Option<Arc<()>>,
    owner: Option<(Option<Selection>, SavedCustomize)>,
    hooks: Option<hooks::Editor>,
    hook_revision: u64,
    confirm: bool,
    pub(super) pending: bool,
    notice: String,
}
impl Customize {
    pub(super) fn hooks_dirty(&self, cx: &App) -> bool {
        self.hooks.as_ref().is_some_and(|editor| editor.dirty(cx))
    }
    pub(super) fn hook_private(&self) -> bool {
        self.shown_tab() == Some("hooks")
    }
    pub(super) fn select_tab(&mut self, tab: &'static str) -> bool {
        if self.pending || !matches!(tab, "skills" | "plugins" | "mcp" | "hooks" | "connectors") {
            return false;
        }
        if self.shown && self.kind == tab {
            return true;
        }
        self.shown = true;
        self.hooks = None;
        self.hook_revision = self.hook_revision.wrapping_add(1);
        self.skills_editor = Default::default();
        self.servers = Default::default();
        self.plugins = Default::default();
        self.instructions = Default::default();
        self.project_mcp = Default::default();
        self.discovery = Default::default();
        self.plugin_decision = Default::default();
        self.manage = Default::default();
        self.inspection = None;
        self.kind = tab;
        self.show_sources = false;
        self.topic = "";
        self.reset_query = true;
        self.offset = 0;
        self.details = None;
        self.skills = None;
        self.owner = None;
        self.confirm = false;
        self.notice.clear();
        true
    }
    pub(super) fn shown_tab(&self) -> Option<&'static str> {
        self.shown.then_some(self.kind)
    }
    pub(super) fn close(&mut self) {
        if self.pending {
            return;
        }
        self.shown = false;
        self.hooks = None;
        self.hook_revision = self.hook_revision.wrapping_add(1);
        self.skills_editor = Default::default();
        self.servers = Default::default();
        self.plugins = Default::default();
        self.instructions = Default::default();
        self.project_mcp = Default::default();
        self.discovery = Default::default();
        self.plugin_decision = Default::default();
        self.manage = Default::default();
        self.inspection = None;
        self.show_sources = false;
        self.topic = "";
        self.reset_query = true;
        self.offset = 0;
        self.details = None;
        self.skills = None;
        self.owner = None;
        self.confirm = false;
        self.notice.clear();
    }
    pub(super) fn reset_search_if_needed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if std::mem::take(&mut self.reset_query) {
            for field in [&self.query, &self.installed_query] {
                if !field.read(cx).value().is_empty() {
                    field.update(cx, |f, cx| f.set_value("", window, cx));
                }
            }
            self.skill_offset = 0;
            self.server_match_offset = 0;
        }
    }
    pub(super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Search by name, publisher or task")
                .validate(|s, _| s.encode_utf16().count() <= 200)
        });
        let installed_query = cx.new(|cx| InputState::new(w, cx)
            .placeholder("Filter installed entries")
            .validate(|s, _| s.encode_utf16().count() <= 200 && !s.contains('\0')));
        let installed_watch = cx.subscribe_in(&installed_query, w, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.customize.skill_offset = 0;
                this.customize.server_match_offset = 0;
                cx.notify();
            }
        });
        let watch = cx.subscribe_in(&query, w, |this, _, e, _, cx| {
            if matches!(e, InputEvent::Change) {
                this.customize.offset = 0;
                this.customize.details = None;
                cx.notify();
            }
        });
        Self {
            reset_query: false,
            shown: false,
            show_sources: false,
            topic: "",
            kind: "skills",
            query,
            _watch: watch,
            offset: 0,
            details: None,
            skills: None,
            skills_editor: Default::default(),
            servers: Default::default(),
            mcp_auth_uncertain: Default::default(),
            plugins: Default::default(),
            instructions: Default::default(),
            project_mcp: Default::default(),
            discovery: Default::default(),
            plugin_decision: Default::default(),
            manage: Default::default(),
            inspection: None,
            inspection_offset: 0,
            inspection_warnings: false,
            skill_offset: 0,
            installed_query,
            _installed_watch: installed_watch,
            server_match_offset: 0,
            attempt: 0,
            pending_customize_owner: None,
            owner: None,
            hooks: None,
            hook_revision: 0,
            confirm: false,
            pending: false,
            notice: String::new(),
        }
    }
}
impl OrdinaryStartupView {
    fn refresh_customize(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.customize.pending || self.selected != self.saved.sidebar.active || self.customize.skill_edits(cx)
            || self.customize.server_edits(cx) || self.customize.plugin_edits(cx)
            || self.customize.instructions.active() || self.customize.project_mcp.active()
        {
            return;
        }
        if self.customize.shown_tab() == Some("mcp") {
            self.inspect_servers(false, cx);
            return;
        }
        if self.customize.shown_tab() == Some("plugins") {
            self.inspect_plugin_settings(cx);
            return;
        }
        let Some(attempt) = self.customize.attempt.checked_add(1) else {
            self.customize.notice = "Customize needs to be reopened before refreshing.".into();
            cx.notify(); return;
        };
        self.customize.attempt = attempt;
        let operation = Arc::new(());
        self.customize.pending_customize_owner = Some(operation.clone());
        let target=self.selected.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let generation = self.saved.generation.clone();
        self.customize.pending = true;
        self.customize.confirm = false;
        self.customize.owner = None;
        self.customize.instructions = Default::default();
        self.customize.inspection = None;
        self.customize.skills = None;
        self.customize.skills_editor = Default::default();
        self.customize.skill_offset = 0;
        self.customize.notice = "Reading the local configuration…".into();
        let request = target.clone();
        let job = cx.background_executor().spawn(async move {
            match request{
                Some(target)=>SavedCustomize::open(profile,&target.project_id,target.task_id.as_deref(),Instant::now()+READ_BUDGET),
                None=>SavedCustomize::profile_only(profile,Instant::now()+READ_BUDGET),
            }
        });
        cx.spawn(async move|this,cx|{
            let result=job.await;let _=this.update(cx,|this,cx|{
                if this.customize.attempt != attempt || !this.customize.pending
                    || !this.customize.pending_customize_owner.as_ref().is_some_and(|owner| Arc::ptr_eq(owner, &operation)) { return; }
                this.customize.pending_customize_owner = None;
                this.customize.pending=false;
                if Arc::ptr_eq(&this.saved.profile, &expected_profile) && this.saved.generation == generation
                    && this.selected==target && this.saved.sidebar.active==target {
                    match result{Ok(owner)=>{this.customize.owner=Some((target,owner));this.customize.notice.clear();},
                      Err(_)=>this.customize.notice="The selected project or its local configuration could not be verified. Refresh after its saved tasks settle.".into()}
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn revoke_customize(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.customize.pending || !self.customize.confirm || self.selected != self.saved.sidebar.active
            || self.customize.server_edits(cx)
        {
            return;
        }
        if self.customize.instructions.active() || self.customize.project_mcp.active() { return; }
        let Some(attempt) = self.customize.attempt.checked_add(1) else {
            self.customize.notice = "Customize needs to be reopened before changing reviews.".into();
            cx.notify(); return;
        };
        let Some((target, mut owner)) = self.customize.owner.take() else {
            return;
        };
        self.customize.confirm = false;
        self.customize.servers = Default::default();
        if target.is_none()||self.selected!=target {
            return;
        }
        self.customize.attempt = attempt;
        let operation = Arc::new(());
        self.customize.pending_customize_owner = Some(operation.clone());
        let expected_profile = self.saved.profile.clone();
        let generation = self.saved.generation.clone();
        self.customize.pending = true;
        let job = cx
            .background_executor()
            .spawn(async move { owner.revoke(Instant::now() + READ_BUDGET) });
        cx.spawn(async move|this,cx|{
            let result=job.await;let _=this.update(cx,|this,cx|{
                if this.customize.attempt != attempt || !this.customize.pending
                    || !this.customize.pending_customize_owner.as_ref().is_some_and(|owner| Arc::ptr_eq(owner, &operation)) { return; }
                this.customize.pending_customize_owner = None;
                this.customize.pending=false;
                if !Arc::ptr_eq(&this.saved.profile, &expected_profile) || this.saved.generation != generation
                    || this.selected != target || this.saved.sidebar.active != target { cx.notify(); return; }
                this.customize.notice=match result{
                    Ok(())=>"The saved extension reviews for this project were revoked.",
                    Err(ColdComposerError::Unknown)=>"The save outcome could not be verified. Inspect the project again before continuing.",
                    Err(_)=>"The saved selection or review changed. Inspect the current project before trying again."
                }.into();cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn customize_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.customize;
        let dirty = state.hooks_dirty(cx) || state.skill_edits(cx) || state.server_edits(cx)
            || state.plugin_edits(cx);
        use gpui_kit::component::{Icon, Selectable};
        let muted = cx.theme().muted_foreground;
        let (browse, _hint, manage) = directory::labels(state.kind);
        let border = cx.theme().border;
        let mut panel = div().min_w_0().flex().flex_col().gap_2();
        if !state.shown {
            return panel.child(Button::new("settings.customize.open").label("Customize")
                .on_activate(busy || dirty,cx.listener(|this,_,w,cx| this.route_catalog_button(w,cx))));
        }
        let mut tabs = div().flex().items_center().flex_wrap().gap_1().p_1().rounded(px(15.)).bg(cx.theme().muted);
        for (kind, label) in [
            ("plugins", "Plugins"), ("skills", "Skills"), ("connectors", "Connectors"),
            ("mcp", "MCP servers"), ("hooks", "Hooks"),
        ] {
            let icon = match kind {
                "plugins" => ShellIcon::Puzzle, "skills" => ShellIcon::Sparkles,
                "connectors" => ShellIcon::Plug, "mcp" => ShellIcon::Server, _ => ShellIcon::Webhook,
            };
            tabs = tabs.child(Button::new(SharedString::from(format!("settings.customize.tab.{kind}")))
                .ghost().icon(icon).rounded(px(14.)).h(px(34.)).selected(state.kind == kind).toggled(state.kind == kind).label(label)
                .bg(if state.kind == kind {cx.theme().primary.opacity(0.15)} else {cx.theme().muted})
                .text_color(if state.kind == kind {cx.theme().primary} else {muted})
                .on_activate(busy || dirty, cx.listener(move |this, _, w, cx| {
                    if this.customize.shown_tab() != Some(kind) {
                        this.select_customize_tab(kind, w, cx);
                    }
                })));
        }
        let inspecting = state.show_sources || state.discovery_private() || state.inspect_private()
            || state.plugin_private() || state.server_private() || state.skill_private()
            || state.owner.is_some() || state.hooks.is_some() || state.confirm;
        let tab = state.kind;
        let open = state.show_sources;
        let mut tools = div().flex().items_center().gap_1();
        if (cfg!(feature = "standalone") || matches!(tab, "skills" | "mcp" | "plugins"))
            && !state.discovery_private() && !state.inspect_private() && !state.plugin_private()
            && !state.server_private() && !state.skill_private()
            && (state.owner.is_none() || (open && tab == "skills"))
            && state.hooks.is_none() && !state.confirm {
            tools = tools.child(Button::new("settings.customize.sources").ghost()
                .icon(ShellIcon::SlidersHorizontal).selected(inspecting)
                .label(if open {"Browse"} else if matches!(tab, "plugins" | "skills") {"Installed"} else {manage})
                .tooltip("Installed extensions and tool sources")
                .on_activate(busy || dirty || state.pending,
                    cx.listener(move |v,_,_,cx| {
                        if v.customize.shown_tab() == Some(tab) && !v.customize.pending && v.customize.show_sources == open {
                            if open && tab == "skills" {
                                if v.customize.skill_private() || v.customize.skill_edits(cx)
                                    || v.customize.inspect_private() || v.customize.confirm { return; }
                                v.customize.owner = None;
                                v.customize.skills = None;
                                v.customize.skill_offset = 0;
                            }
                            v.customize.show_sources = !open;
                            v.customize.details = None;
                            if !open && matches!(tab, "plugins" | "skills" | "mcp") {
                                v.refresh_customize(cx);
                            }
                            cx.notify();
                        }
                    })));
        }
        panel=panel.child(div().flex().items_center().justify_between().flex_wrap().gap_2()
            .border_b_1().border_color(border).pb_2().child(tabs).child(tools));
        if state.kind == "skills" && state.instructions.active() {
            return panel.child(self.instruction_controls(busy, cx));
        }
        if state.kind == "mcp" && state.project_mcp.active() {
            return panel.child(self.project_mcp_controls(busy, cx));
        }
        if inspecting && tab != "hooks" {
            panel = panel.child(div().pt_2().font_weight(FontWeight::SEMIBOLD).child(manage));
        }
        if inspecting && cfg!(feature = "standalone") {
            panel = panel.child(self.discovery_controls(busy || dirty || state.confirm, cx));
            if state.discovery_private() { return panel; }
        }
        #[cfg(feature = "standalone")]
        if state.kind == "connectors" && inspecting {
            panel = panel.child(self.muse_connector_shortcuts(busy || dirty, cx));
        }
        if state.kind == "hooks" && (inspecting || !state.notice.is_empty()) {
            panel = panel.child(self.hook_controls(busy, cx));
        }
        if inspecting && matches!(state.kind,"skills"|"mcp"|"plugins") {panel = panel.child(
            Button::new("settings.customize.inspect")
                .label(match state.kind{"mcp"=>"View configured servers","plugins"=>"View installed plugins",_=>"View local skills"})
                .on_activate(
                    busy || dirty || self.selected != self.saved.sidebar.active,
                    cx.listener(|this, _, _, cx| this.refresh_customize(cx)),
                ),
        );
        }
        if state.kind == "mcp" && (inspecting || state.reviewing_server_recipe() || !state.notice.is_empty()) {
            panel = panel.child(self.server_controls(busy, cx));
            if state.reviewing_server_recipe() { return panel; }
        }
        if state.kind == "plugins" {
            panel = panel.child(self.plugin_controls(busy, cx));
            if state.plugin_private() || state.inspect_private() { return panel; }
        }
        if let Some((_, owner)) = state.owner.as_ref().filter(|(s, _)| {
            s == &self.selected && self.selected == self.saved.sidebar.active
                && (state.kind != "mcp" || self.server_project_visible())
        }) {
            if state.kind=="mcp" {
            if self.selected.is_some(){
            if cfg!(feature = "standalone") && !state.confirm {
                panel = panel.child(self.project_mcp_controls(busy || dirty, cx));
            }
            panel = panel.child("Selected project MCP declarations");
            if !owner.declarations_available {
                panel = panel.child("This project’s MCP configuration could not be verified.");
            } else if owner.declarations.is_empty() {
                panel = panel.child("No public server declarations were found.");
            }
            for row in &owner.declarations {
                panel = panel.child(format!("{} · {} · {}", row.name, row.origin, row.transport));
            }
            if owner.withheld > 0 {
                panel = panel.child(format!("{} declarations withheld", owner.withheld));
            }
            }
            }
            if state.kind == "skills" {
                if cfg!(feature = "standalone") && self.selected.is_some() && !state.confirm {
                    panel = panel.child(self.instruction_controls(busy || dirty, cx));
                }
                panel = panel.child(self.customize_skill_controls(busy, cx));
            }
            if matches!(state.kind,"mcp"|"skills") && (owner.project_record || owner.mcp_record) {
                panel = panel.child(if owner.project_record && owner.mcp_record {
                    "Saved reviews for project instructions and MCP declarations"
                } else if owner.mcp_record {
                    "Saved review for project MCP declarations"
                } else {
                    "Saved review for project instructions"
                });
                if state.confirm {
                    panel=panel.child("Revoke this project's saved instruction and MCP reviews? Future connections will require a new review.").child(Button::new("settings.customize.revoke.confirm").label("Confirm revoke project reviews").on_activate(busy,cx.listener(|this,_,_,cx|this.revoke_customize(cx))))
                  .child(Button::new("settings.customize.revoke.cancel").label("Keep project reviews").on_activate(busy,cx.listener(|this,_,_,cx|{this.customize.confirm=false;cx.notify();})));
                } else {
                    panel = panel.child(
                        Button::new("settings.customize.revoke")
                            .label("Revoke project reviews")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, _, cx| {
                                    this.customize.confirm = true;
                                    cx.notify();
                                }),
                            ),
                    );
                }
            }
        }
        if open && state.kind != "hooks" && !state.confirm && (state.owner.is_none() || tab == "skills") {
            if !matches!(state.kind, "plugins" | "mcp") && !state.notice.is_empty() {
                panel = panel.child(div().id("settings.customize.status").role(Role::Status).child(state.notice.clone()));
            }
            return panel;
        }
        let topic = state.topic;
        let total_available = catalog().iter().filter(|e| e.kind == state.kind).count();
        panel = panel.child(div().id("settings.customize.heading").role(Role::Heading)
            .flex().items_center().gap_2().pt_3()
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(browse))
            .child(div().text_xs().text_color(muted).rounded_lg().px_2().py_1()
                .bg(cx.theme().muted).child(total_available.to_string())))
            ;
        let search_query = state.query.read(cx).value().to_string();
        let search_field = state.query.clone();
        let search_kind = state.kind;
        let search_offset = state.offset;
        let mut search=div().flex().items_center().gap_2().w_full().min_w_0()
            .child(div().flex_1().min_w_0().child(Input::new(&state.query)
                .prefix(Icon::new(ShellIcon::Search).size(px(15.)).text_color(muted))
                .aria_label("Search by name, publisher or task")));
        if !search_query.is_empty() {
            let field = search_field.clone();
            search = search.child(Button::new("settings.customize.search.clear").ghost().icon(ShellIcon::X).accessibility_label("Clear recommendations search")
                .on_activate(busy, cx.listener(move |v, _, w, cx| {
                    if v.section != Section::Appearance || v.customize.shown_tab() != Some(search_kind)
                        || v.customize.query != field || v.customize.pending || !w.is_visible() || !w.is_window_active()
                        || shortcuts::native_composition()
                        || field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()) { return; }
                    field.update(cx, |input, cx| { input.set_value("", w, cx); input.focus(w, cx); });
                })));
        }
        panel = panel.child(search);
        let mut filters = div().flex().flex_wrap().gap_1().items_center();
        for key in directory::topics(search_kind) {
            filters = filters.child(Button::new(SharedString::from(format!("settings.customize.topic.{key}")))
                .ghost().compact().label(directory::category_label(key)).selected(topic==key).toggled(topic==key)
                .text_color(if topic==key {cx.theme().foreground} else {muted})
                .on_activate(busy || state.pending, cx.listener(move |v,_,w,cx| {
                    if v.customize.shown_tab()!=Some(search_kind) || v.customize.topic!=topic
                        || v.customize.pending || !w.is_window_active() || shortcuts::native_composition() { return; }
                    v.customize.topic=key;
                    v.customize.offset=0;
                    v.customize.details=None;
                    cx.notify();
                })));
        }
        panel = panel.child(filters);
        let matched = directory::filtered(state.kind, &search_query, topic);
        let total = matched.len();
        let limit = 30;
        if total == 0 {
            panel = panel.child(div().id("settings.customize.search.empty").role(Role::Status)
                .child("No matches. Try another search or select All."));
        } else if total > 30 || !search_query.is_empty() || !topic.is_empty() {
            panel = panel.child(div().text_sm().text_color(muted).child(format!(
                "{}–{} of {total}", state.offset + 1, (state.offset + 30).min(total)
            )));
        }
        let mut grid = div().min_w_0().flex().flex_wrap().gap_x_4();
        for entry in matched.iter().skip(state.offset).take(limit) {
            let id = entry.id.clone();
            let expanded=state.details.as_deref()==Some(id.as_str());
            let title=display_title(entry);
            let row_query = search_query.clone();
            let row_field = search_field.clone();
            let publisher = if title.eq_ignore_ascii_case(&entry.publisher) {
                directory::category_label(&entry.category).to_owned()
            } else {
                let publisher = match entry.publisher.as_str() { "openai" => "OpenAI", other => other };
                format!("{}  ·  {}", directory::category_label(&entry.category), publisher)
            };
            let tile = Button::new(SharedString::from(format!("settings.customize.item.{}", entry.id)))
                .ghost().selected(expanded).toggled(expanded).w_full().min_w_0().h(px(68.)).rounded(px(14.)).px_3().bg(cx.theme().muted.opacity(0.55))
                .accessibility_label(format!("{title} · {publisher} · {}",entry.summary))
                .tooltip(entry.summary.clone())
                .child(div().flex().items_center().min_w_0().w_full().gap_3()
                    .child(directory::mark(entry,cx))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().truncate().text_sm().text_color(muted).child(entry.summary.clone()))))
                .on_activate(
                    busy || state.pending,
                    cx.listener(move |this, _, w, cx| {
                        if this.section != Section::Appearance || this.closing || this.opening
                            || this.customize.pending || this.customize.shown_tab() != Some(search_kind)
                            || this.customize.query != row_field || this.customize.offset != search_offset
                            || row_field.read(cx).value().as_ref() != row_query.as_str()
                            || this.customize.topic != topic || !recommendation_visible(search_kind, &row_query, topic, search_offset, &id)
                            || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
                            || row_field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()) { return; }
                        this.customize.details = if this.customize.details.as_deref() == Some(&id) {
                            None
                        } else {
                            Some(id.clone())
                        };
                        cx.notify();
                    }),
                );
            let cell = div().flex_grow(1.).min_w(px(268.)).max_w_full().py_1()
                .child(tile);
            if !expanded {
                grid = grid.child(cell.w(relative(0.48)));
                continue;
            }
            panel = panel.child(grid).child(cell.w_full());
            grid = div().min_w_0().flex().flex_wrap().gap_x_4();
            {
                let detail = div().flex().flex_col().gap_2().p_3().rounded_lg()
                    .bg(cx.theme().muted.opacity(0.45)).text_sm()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(publisher))
                    .children((entry.description != entry.summary).then(|| entry.description.clone()))
                    .child(div().pt_1().font_weight(FontWeight::SEMIBOLD).child(match entry.compatibility.as_str() {
                        "unverified" => "Setup · Compatibility unverified", "template" => "Draft template",
                        "recipe" => "Server setup", _ => "Setup requirements",
                    }))
                    .child(div().text_color(muted).child(entry.setup.clone()));
                panel = panel.child(detail);
                if !inspecting && matches!(tab, "plugins" | "skills") {
                    panel = panel.child(Button::new("settings.customize.setup.local").compact()
                        .label(if tab == "plugins" {"Manage local plugins"} else {"Manage local skills"})
                        .on_activate(busy || dirty || state.pending, cx.listener(move |v,_,_,cx| {
                            if v.customize.shown_tab() != Some(tab) || v.customize.pending { return; }
                            v.customize.show_sources = true;
                            v.customize.details = None;
                            v.refresh_customize(cx);
                            cx.notify();
                        })));
                }
                if state.kind == "hooks" {
                    if !inspecting && state.notice.is_empty() {
                        panel = panel.child(self.hook_controls(busy, cx));
                    }
                    panel = panel.child(self.hook_starter(*entry, busy, cx));
                }
                if let Some(setup) = self.server_recipe_controls(*entry, busy || dirty, cx) {
                    panel = panel.child(setup);
                }
            }
        }
        panel = panel.child(grid);
        if total > 30 {
            let prev_query = search_query.clone(); let next_query = search_query.clone();
            let prev_field = search_field.clone(); let next_field = search_field.clone();
            panel = panel
                .child(
                    Button::new("settings.customize.prev")
                        .label("Previous recommendations")
                        .on_activate(
                            busy || state.offset == 0,
                            cx.listener(move |this, _, w, cx| {
                                if this.section != Section::Appearance || this.closing || this.opening
                                    || this.busy() || this.customize.pending || this.customize.topic != topic || this.customize.shown_tab() != Some(search_kind)
                                    || this.customize.query != prev_field || !w.is_visible() || !w.is_window_active()
                                    || shortcuts::native_composition()
                                    || prev_field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()) { return; }
                                let query = prev_field.read(cx).value().to_string();
                                let Some(next) = recommendation_page_step(search_kind, this.customize.kind,
                                    &prev_query, &query, search_offset, this.customize.offset,
                                    directory::filtered(search_kind, &query, topic).len(), false) else { return; };
                                this.customize.offset = next;
                                this.customize.details = None;
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("settings.customize.next")
                        .label("More recommendations")
                        .on_activate(
                            busy || state.offset.saturating_add(30) >= total,
                            cx.listener(move |this, _, w, cx| {
                                if this.section != Section::Appearance || this.closing || this.opening
                                    || this.busy() || this.customize.pending || this.customize.topic != topic || this.customize.shown_tab() != Some(search_kind)
                                    || this.customize.query != next_field || !w.is_visible() || !w.is_window_active()
                                    || shortcuts::native_composition()
                                    || next_field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()) { return; }
                                let query = next_field.read(cx).value().to_string();
                                let Some(next) = recommendation_page_step(search_kind, this.customize.kind,
                                    &next_query, &query, search_offset, this.customize.offset,
                                    directory::filtered(search_kind, &query, topic).len(), true) else { return; };
                                this.customize.offset = next;
                                this.customize.details = None;
                                cx.notify();
                            }),
                        ),
                );
        }
        if !matches!(state.kind, "hooks" | "mcp" | "plugins") && !state.notice.is_empty() {
            panel = panel.child(
                div()
                    .id("settings.customize.status")
                    .role(Role::Status)
                    .child(state.notice.clone()),
            );
        }
        panel
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn native_customize_catalog_matches_original_recommended_directory() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let original=std::process::Command::new("node").current_dir(repo).args(["--input-type=module","-e",r#"
import{searchCuratedExtensions as search}from'./src/shared/extension-catalog.mjs';
const samples=[['skills',''],['plugins',''],['mcp',''],['connectors',''],['hooks',''],['skills',' GitHub '],['mcp','unknown unmatched source']];
const all=samples.map(([kind,query])=>{let cursor,rows=[];do{const page=search({kind,query,cursor});rows.push(...page.entries.map(r=>r.id));cursor=page.nextCursor;}while(cursor);return{kind,query,rows};});console.log(JSON.stringify(all));
"#]).output().unwrap();
    assert!(original.status.success());
    let samples: serde_json::Value = serde_json::from_slice(&original.stdout).unwrap();
    for sample in samples.as_array().unwrap() {
        let ids = results(
            sample["kind"].as_str().unwrap(),
            sample["query"].as_str().unwrap(),
        )
        .iter()
        .map(|r| &r.id)
        .collect::<Vec<_>>();
        assert_eq!(serde_json::to_value(ids).unwrap(), sample["rows"]);
    }
}

#[path = "ordinary_customize_cli.rs"]
mod cli;

#[cfg(test)]
mod recommendation_focus_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn topic_results_preserve_catalog_identity_and_paging() {
        for kind in ["plugins","skills","connectors","mcp","hooks"] {
            let all = results(kind, "");
            let mut seen = 0;
            for topic in directory::topics(kind).into_iter().skip(1) {
                assert_ne!(directory::category_label(topic), "Other");
                for entry in directory::filtered(kind, "", topic) {
                    assert_eq!(entry.category, topic);
                    assert!(all.iter().any(|row| std::ptr::eq(*row,entry)));
                    assert!(!recommendation_visible(kind, "", "unknown", 0, &entry.id));
                    seen += 1;
                }
            }
            assert_eq!(seen, all.len());
        }
    }

    #[::core::prelude::v1::test]
    fn plugin_guides_match_their_readable_titles() {
        let item = catalog().iter().find(|item| item.kind == "plugins" && item.title == "pr-review-toolkit").unwrap();
        assert_eq!(display_title(item), "PR Review Toolkit");
        assert!(results("plugins", &display_title(item)).iter().any(|row| row.id == item.id));
    }
    #[::core::prelude::v1::test]
    fn pagination_rejects_stale_query_page_and_empty_results() {
        assert_eq!(recommendation_page_step("apps", "apps", "", "", 0, 0, 61, true), Some(30));
        assert_eq!(recommendation_page_step("apps", "apps", "", "", 30, 30, 61, false), Some(0));
        assert_eq!(recommendation_page_step("apps", "plugins", "", "", 0, 0, 61, true), None);
        assert_eq!(recommendation_page_step("apps", "apps", "old", "new", 0, 0, 61, true), None);
        assert_eq!(recommendation_page_step("apps", "apps", "", "", 0, 30, 61, true), None);
        assert_eq!(recommendation_page_step("apps", "apps", "", "", 0, 0, 0, true), None);
        assert_eq!(recommendation_page_step("apps", "apps", "", "", 60, 60, 61, true), None);
        assert_eq!(recommendation_page_step("apps", "apps", "", "", 31, 31, 61, false), None);
    }
    #[::core::prelude::v1::test]
    fn recommendation_review_rejects_stale_query_and_page() {
        let entry = catalog().first().expect("recommendation catalog");
        assert!(recommendation_visible(&entry.kind, &entry.title, "", 0, &entry.id));
        assert!(!recommendation_visible(&entry.kind, "no-such-recommendation-0123456789", "", 0, &entry.id));
        assert!(!recommendation_visible(&entry.kind, &entry.title, "", usize::MAX, &entry.id));
    }
}
