use crate::{
    accessibility::DirectButtonActivation,
    ordinary_code_view::{TOOL_GROUPS, ToolGroup},
};
#[cfg(not(feature = "standalone"))]
use crate::{ordinary_code_actor::OrdinaryCodeActor,ordinary_code_view::OrdinaryCodeView};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{component::{button::Button, ActiveTheme}, *};
use gpui_kit::{assets::IconName as ShellIcon, component::{button::ButtonVariants as _, Selectable as _}};
use musebench_platform::{
    ordinary_admission::OrdinaryProfileMode,
    ordinary_profile::OrdinaryProfile,
    process::{OrdinaryWorker, ProcessError},
};
use serde::Deserialize;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "ordinary_sidebar_account.rs"]
mod sidebar_account;
#[path = "ordinary_startup_welcome.rs"]
mod welcome;
#[path = "ordinary_workspace_rail.rs"]
mod workspace_rail;
#[path="ordinary_workspace_motion.rs"]
mod workspace_motion;
#[path = "ordinary_interaction_motion.rs"]
mod interaction_motion;
#[path = "ordinary_startup_control.rs"]
mod read_control;
#[path = "ordinary_startup_document_viewer.rs"]
mod document_viewer;
#[path = "ordinary_startup_cli.rs"]
mod local_cli;
#[path="ordinary_studio.rs"] mod studio;
#[path = "ordinary_startup_temporary_chat.rs"]
mod temporary_chat;
#[path="ordinary_startup_project_actions.rs"] mod project_actions;
#[path="ordinary_startup_run_options.rs"]
mod run_options;
#[cfg(feature="standalone")]
#[path="ordinary_startup_tray.rs"]
mod workspace_tray;
#[path = "ordinary_startup_appearance.rs"]
mod appearance;
#[path = "ordinary_startup_updates.rs"]
mod updates;
#[path="ordinary_startup_settings_routes.rs"]
mod settings_routes;
#[path = "ordinary_startup_composer.rs"]
mod composer;
#[path = "ordinary_startup_shortcuts.rs"]
mod shortcuts;
#[path = "ordinary_startup_browser_handoff.rs"]
mod browser_handoff;
#[cfg(feature = "standalone")]
#[path = "ordinary_startup_palette.rs"]
mod palette;
pub(crate) use shortcuts::native_composition;
#[path = "ordinary_startup_visits.rs"]
mod visits;
#[path = "ordinary_startup_destinations.rs"]
mod destinations;
#[path = "ordinary_startup_imports.rs"]
mod imports;
#[path = "ordinary_startup_import_review.rs"]
mod import_review;
#[path = "ordinary_startup_overview.rs"]
mod overview;
#[path = "ordinary_startup_gallery.rs"]
mod gallery;
#[path = "ordinary_startup_guidance.rs"]
mod guidance;
#[path="ordinary_connection_mark.rs"] mod connection_art;
use connection_art::connection_mark;
#[path="ordinary_startup_customize.rs"] mod customize;
#[path = "ordinary_startup_goal.rs"]
mod goal;
#[path = "ordinary_startup_finance.rs"]
mod finance;
#[path = "ordinary_startup_history_tools.rs"]
mod history_tools;
#[path="ordinary_startup_reports.rs"]
mod reports;
#[path="ordinary_startup_checkpoints.rs"]
mod checkpoints;
#[path = "ordinary_startup_schedules.rs"]
mod saved_schedules;
#[path = "ordinary_chat_summary.rs"]
mod chat_summary;
#[path = "ordinary_startup_prompt_shelf.rs"]
mod saved_shelf;
#[path = "ordinary_startup_queue.rs"]
mod prompt_queue;
#[path = "ordinary_startup_chat_relations.rs"]
mod chat_relations;
#[path = "ordinary_startup_chat_library.rs"]
mod chat_library;
#[path = "ordinary_startup_navigation.rs"]
mod navigation;
#[path = "ordinary_startup_plan.rs"]
mod plan;
#[path = "ordinary_startup_demo.rs"]
mod demo;
#[path = "ordinary_startup_project_preview.rs"]
mod project_preview;
#[path = "ordinary_startup_feedback.rs"]
mod feedback;
#[cfg(not(feature = "standalone"))]
#[path = "ordinary_startup_handoff.rs"]
mod handoff;
#[path = "ordinary_startup_personal.rs"]
mod personal_destinations;
#[cfg(feature="standalone")]
#[path="ordinary_personal_pins_export.rs"]
mod personal_pins_export;
#[path = "ordinary_startup_profile.rs"]
mod profile_activity;
#[path = "ordinary_startup_spaces.rs"]
mod spaces;
#[path = "ordinary_startup_sites.rs"]
mod sites;
#[path = "ordinary_startup_work.rs"]
mod work;
pub(crate) use work::{retained_word_layout, retained_word_parts};

const READ_BUDGET: Duration = Duration::from_secs(2);
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Selection {
    project_id: String,
    task_id: Option<String>,
}
#[derive(Clone,Deserialize)]
struct Project {
    id: String,
    name: String,
}
#[derive(Clone,Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskRow {
    id: String,
    title: String,
    mode:String,
    project_id: String,
}
#[derive(Deserialize)]
struct Sidebar {
    #[serde(skip)]
    collections: sidebar_collections::Collections,
    active: Option<Selection>,
    #[serde(default, rename = "activeProjectRoot")]
    active_project_root: Option<String>,
    projects: Vec<Project>,
    #[serde(default,rename="projectPage")]
    project_page:Option<project_pages::ProjectPageInfo>,
    #[serde(skip)]
    project_focus:Option<Project>,
    tasks: Vec<TaskRow>,
    #[serde(default, rename="chatPage")]
    chat_page: Option<sidebar_pages::PageInfo>,
    #[serde(skip)]
    focus: Option<TaskRow>,
}
#[path="ordinary_startup_sidebar_pages.rs"]
mod sidebar_pages;
#[path="ordinary_startup_sidebar_collections.rs"]
mod sidebar_collections;
#[path="ordinary_startup_project_pages.rs"]
mod project_pages;
#[path="ordinary_startup_notifications.rs"]
mod saved_notifications;
#[path="ordinary_startup_saved_history.rs"]
mod saved_history;
#[path="ordinary_history_viewport.rs"]
mod history_viewport;
#[path="ordinary_reply_stream.rs"]
mod reply_stream;
#[path="ordinary_startup_response_actions.rs"] mod reply_actions;
use saved_history::Message;
pub(crate) struct SavedWorkspace {
    profile: Arc<OrdinaryProfile>,
    inputs: crate::ordinary_payload::OrdinaryPayload,
    generation: String,
    sidebar: Sidebar,
    preferences:Option<Arc<musebench_platform::ordinary_profile::SavedAppearance>>,
}
/// A narrow startup diagnosis. These variants do not assert why saved data
/// could not be projected and do not authorize modifying the profile.
#[cfg(feature = "standalone")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BootstrapFailure { NoSavedSidebar, InvalidSidebar, ReadUnavailable, NewWorkspaceUnavailable }
#[cfg(feature = "standalone")]
impl std::fmt::Display for BootstrapFailure {
    fn fmt(&self, f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.write_str(match self {
            Self::NoSavedSidebar => "Saved workspace sidebar unavailable",
            Self::InvalidSidebar => "Saved workspace sidebar could not be decoded",
            Self::ReadUnavailable => "Saved workspace read could not be confirmed",
            Self::NewWorkspaceUnavailable => "New workspace initialization could not be confirmed",
        })
    }
}
#[cfg(feature = "standalone")]
impl std::error::Error for BootstrapFailure {}

pub(crate) enum WorkspaceStart {
    Saved(SavedWorkspace),
#[cfg(not(feature = "standalone"))]
    Full(OrdinaryCodeActor),
}
impl WorkspaceStart {
    pub(crate) fn prepare(
        mode: OrdinaryProfileMode,
        profile: Arc<OrdinaryProfile>,
        inputs: crate::ordinary_payload::OrdinaryPayload,
        generation: String,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        #[cfg(not(feature = "standalone"))]
        if mode == OrdinaryProfileMode::New {
            OrdinaryWorker::initialize_new_workspace(profile.clone())?;
        }
        #[cfg(feature = "standalone")]
        let mut failure = BootstrapFailure::ReadUnavailable;
        let sidebar = match mode {
            #[cfg(all(windows, feature = "standalone"))]
            OrdinaryProfileMode::New => OrdinaryWorker::initialize_and_read_sidebar(profile.clone(), READ_BUDGET),
            _ => OrdinaryWorker::open_bootstrap_sidebar(profile.clone(), Instant::now() + READ_BUDGET),
        };
        match sidebar {
            Ok(Some(value)) => {
                if let Ok(sidebar) = serde_json::from_value::<Sidebar>(value) {
                    eprintln!("ordinary-native-startup: saved-workspace ready");
                    let preferences=musebench_platform::ordinary_profile::SavedAppearance::read(profile.clone()).ok().map(Arc::new);
                    return Ok(Self::Saved(SavedWorkspace { preferences, profile, inputs, generation, sidebar }));
                }
                #[cfg(feature = "standalone")]
                { failure = BootstrapFailure::InvalidSidebar; }
            }
            Err(error @ (ProcessError::MigrationRecoveryRequired | ProcessError::ProjectCheckRecoveryRequired)) => return Err(error.into()),
            Ok(None) => { #[cfg(feature = "standalone")] { failure = BootstrapFailure::NoSavedSidebar; } }
            Err(_) => {}
        }
        if mode == OrdinaryProfileMode::New {
            #[cfg(feature = "standalone")]
            return Err(BootstrapFailure::NewWorkspaceUnavailable.into());
            #[cfg(not(feature = "standalone"))]
            return Err(ProcessError::Rejected.into());
        }
        #[cfg(feature = "standalone")]
        return Err(failure.into());
        #[cfg(not(feature = "standalone"))]
        {
        let worker_inputs=inputs.worker().ok_or("This profile requires the full MuseBench package to open")?.clone();
        Ok(Self::Full(OrdinaryCodeActor::adopt(
            OrdinaryWorker::launch_shared(profile, worker_inputs, generation)?,
        )?))
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Home,
    Overview,
    Imports,
    RunOptions,
    Profile,
    Goal,
    PromptShelf,
    Personal,
    Guidance,
    Appearance,
    Code,
    Work,
    Finance,
    Sites,
    Spaces,
}
#[path = "ordinary_startup_auto_preview.rs"]
mod auto_preview;
/// A late checkout callback must neither release a newer operation nor
/// modify the unrelated chat/navigation loading flag. Dropping a cancelled
/// callback also releases its busy state without waiting for another event.
#[derive(Default)]
struct GitLoad(std::sync::Weak<()>);

impl GitLoad {
    fn begin(&mut self) -> Arc<()> {
        let token = Arc::new(());
        self.0 = Arc::downgrade(&token);
        token
    }

    fn active(&self) -> bool { self.0.strong_count() > 0 }

    fn finish(&mut self, token: &Arc<()>) -> bool {
        if !self.0.ptr_eq(&Arc::downgrade(token)) { return false; }
        self.0 = std::sync::Weak::new();
        true
    }
}

#[::core::prelude::v1::test]
fn git_loading_rejects_out_of_order_results_and_releases_cancelled_callbacks() {
    let mut state = GitLoad::default();
    let stale = state.begin();
    let current = state.begin();
    assert!(!state.finish(&stale));
    assert!(state.active());
    assert!(state.finish(&current));
    assert!(!state.finish(&current));
    let cancelled = state.begin();
    drop(cancelled);
    assert!(!state.active());
}

pub(crate) struct OrdinaryStartupView {
    auto_preview: auto_preview::AutoPreview,
    document_viewer: Option<document_viewer::Viewer>,
    document_opener: FocusHandle,
    project_documents_opener: FocusHandle,
    #[cfg(feature="standalone")]
    personal_browser: personal_destinations::Pane,
    #[cfg(feature="standalone")]
    personal_pins_export: personal_pins_export::Transfer,
    #[cfg(feature="standalone")]
    session_browser: personal_destinations::SessionBrowser,
    #[cfg(feature = "standalone")]
    palette: Option<palette::Palette>,
    #[cfg(feature="standalone")]
    palette_usage: palette::Usage,
    keyboard: shortcuts::WorkspaceKeyboard,
    visits: visits::History,
    destinations: destinations::Directory,
    overview: overview::Overview,
    gallery: gallery::Gallery,
    imports: imports::Imports,
    import_review: import_review::ReviewState,
    imports_visible: bool,
    app_control: read_control::Session,
    notices: saved_notifications::Pane,
    #[cfg(feature="standalone")]
    tray: workspace_tray::Pane,
    schedule_pane: saved_schedules::Pane,
    schedule_runtime: saved_schedules::ScheduleRuntimeUi,
    profile_activity: profile_activity::Pane,
    saved: SavedWorkspace,
    selected: Option<Selection>,
    section: Section,
    workspace_expanded: bool,
    code_workspace_expanded: bool,
    projects_collapsed: bool,
    personal_product: bool,
    motion: workspace_motion::WorkspaceMotion,
    code_return: Section,
    muse_return: Section,
    messages: Vec<Message>,
    saved_context:Option<(Selection,musebench_platform::native_context_usage::SavedContextUsage)>,
    usage_details:Option<Selection>,
    tool_activity:tool_activity::Pane,
    run_report:saved_run_report::State,
    saved_commands:saved_commands::Pane,
    focus_new_chat: Option<Selection>,
    #[cfg(all(test,feature="standalone",debug_assertions))]
    fixture_chat_discovery: Option<(Arc<musebench_platform::windows_services::VerifiedMuseExecutable>,String)>,
    history_viewport: history_viewport::HistoryViewport,
    prompt_rail:saved_history::prompt_timeline::Rail,
    before: Option<String>,
    after: Option<String>,
    at_search_hit: bool,
    loading: bool,
    git_load: GitLoad,
    opening: bool,
    closing: bool,
    status: String,
    project_actions:project_actions::ProjectActions,
    options:run_options::OptionsPane,
    local_cli: local_cli::LocalCli,
    #[cfg(all(test,feature="standalone",debug_assertions))]
    sample_office:Option<bool>,
    studio:studio::Studio,
    temporary_chat: temporary_chat::Pane,
    background_chats: local_cli::BackgroundChats,
    appearance:appearance::Appearance,
    updates: updates::Updates,
    settings_routes: settings_routes::SettingsRoutes,
    #[cfg(feature = "standalone")]
    billing_windows: Option<crate::webview::billing::BillingWindows>,
    #[cfg(feature = "standalone")]
    billing_close_pending: bool,
    _appearance_subscription:Subscription,
    goal:goal::GoalEditor,
    guidance: guidance::Guidance,
    discovery_grant:Option<musebench_platform::ordinary_profile::DiscoveryGrant>,
    customize:customize::Customize,
    composer: composer::Composer,
    chat_focus: bool,
    chat_tools_expanded: bool,
    account_open: bool,
    welcome_open: bool,
    navigation: navigation::Navigation,
    plan: plan::PlanEditor,
    project_preview: project_preview::PreviewPane,
    vite_cleanup_unknown:bool,
    handoff_unknown:bool,
    feedback: Option<feedback::Feedback>,
    page_changed: bool,
    project_page_changed: bool,
    chat_library: chat_library::Library,
    prompt_queue:prompt_queue::QueuePane,
    shelf:saved_shelf::ShelfPane,
    reports:reports::ReportPanel,
    checkpoints:checkpoints::CheckpointPane,
    response_actions: reply_actions::ResponseActions,
    history_tools:history_tools::HistoryTools,
    summary: Option<chat_summary::Summary>,
    work: work::WorkBrowse,
    finance: finance::FinanceBrowse,
    sites: Option<sites::StartupSites>,
    spaces_actor: spaces::LocalSpaces,
    spaces: Option<spaces::StartupSpaces>,
#[cfg(not(feature = "standalone"))]
    full: Option<Entity<OrdinaryCodeView>>,
    selection_warning: bool,
}
impl OrdinaryStartupView {
    fn has_full_view(&self) -> bool {
        #[cfg(not(feature = "standalone"))]
        { self.full.is_some() }
        #[cfg(feature = "standalone")]
        { false }
    }
    #[cfg(feature = "standalone")]
    fn open_destination(&mut self, _group: Option<ToolGroup>, _personal: bool, _window: &mut Window, cx: &mut Context<Self>) {
        self.status="This feature requires the full MuseBench package.".into();
        cx.notify();
    }
    pub(crate) fn new(saved: SavedWorkspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let selected = saved.sidebar.active.clone();
        // Empty profiles start in Meta AI Chat. Preserve saved coding sessions on restart.
        let personal_product = cfg!(feature="standalone") && saved.inputs.worker().is_none()
            && selected.is_none() && saved.sidebar.projects.is_empty();
        let appearance=appearance::Appearance::new(saved.preferences.clone());
        appearance.apply(window,cx);
        let appearance_subscription=cx.observe_window_appearance(window,|this,window,cx|{
            if !this.has_full_view() && this.appearance.review.as_ref().is_none_or(|r|r.value.theme=="system"){this.appearance.apply(window,cx);cx.notify();}
        });
        let goal=goal::GoalEditor::new(window,cx);
        let guidance=guidance::Guidance::new(window,cx);
        let composer = composer::Composer::new(window, cx);
        let navigation=navigation::Navigation::new(window,cx);
        let work = work::WorkBrowse::new(saved.profile.clone());
        let finance = finance::FinanceBrowse::new(saved.profile.clone());
        let spaces_actor = spaces::LocalSpaces::new(saved.profile.clone(), cx);
        let mut this = Self {
            auto_preview: Default::default(),
            document_viewer: None,
            document_opener: cx.focus_handle(),
            project_documents_opener: cx.focus_handle(),
            project_actions:Default::default(),
            options:Default::default(),
            local_cli: local_cli::LocalCli::default(),
            #[cfg(all(test,feature="standalone",debug_assertions))]
            sample_office:None,
            studio:studio::Studio::new(window,cx),
            temporary_chat: Default::default(),
            background_chats: Default::default(),
            discovery_grant:None,
            customize:customize::Customize::new(window,cx),
            goal,guidance,appearance,_appearance_subscription:appearance_subscription,
            updates: Default::default(),
            settings_routes:Default::default(),
            #[cfg(feature = "standalone")]
            billing_windows: None,
            #[cfg(feature = "standalone")]
            billing_close_pending: false,
            saved,
            selected,
            section: if personal_product { Section::Personal } else { Section::Code },
            workspace_expanded: false,
            code_workspace_expanded: false,
            projects_collapsed: false,
            personal_product,
            motion: Default::default(),
            code_return: Section::Code,
            muse_return: Section::Personal,
            #[cfg(feature = "standalone")]
            palette: None,
            #[cfg(feature="standalone")]
            palette_usage: Default::default(),
            keyboard: shortcuts::WorkspaceKeyboard::new(window,cx),
            visits: visits::History::default(),
            destinations: destinations::Directory::new(),
            overview: Default::default(),
            gallery: Default::default(),
            prompt_rail:saved_history::prompt_timeline::Rail::new(cx),
            #[cfg(feature="standalone")]
            session_browser: Default::default(),
            imports: imports::Imports::new(window, cx),
            import_review: import_review::ReviewState::default(),
            imports_visible: false,
            notices: Default::default(),
            #[cfg(feature="standalone")]
            tray: Default::default(),
            app_control: Default::default(),
            #[cfg(feature="standalone")]
            personal_browser:personal_destinations::Pane::with_default_chat(personal_product),
            #[cfg(feature="standalone")]
            personal_pins_export:Default::default(),
            schedule_pane: saved_schedules::Pane::default(),
            schedule_runtime: saved_schedules::ScheduleRuntimeUi::default(),
            profile_activity: Default::default(),
            messages: Vec::new(),
            saved_context:None,usage_details:None,tool_activity:Default::default(),run_report:Default::default(),saved_commands:Default::default(),
            focus_new_chat: None,
            #[cfg(all(test,feature="standalone",debug_assertions))]
            fixture_chat_discovery: None,
            history_viewport: history_viewport::HistoryViewport::new(),
            before: None,
            after: None,
            at_search_hit:false,
            loading: false,
            git_load: GitLoad::default(),
            opening: false,
            closing: false,
            status: "Saved workspace".into(),
            composer,
            chat_focus: false,
            chat_tools_expanded: false,
            account_open: false,
            welcome_open: false,
            navigation,
            plan: Default::default(),
            project_preview: Default::default(),
            vite_cleanup_unknown:false,
            handoff_unknown:false,
            feedback: None,
            page_changed: false,
            project_page_changed: false,
            chat_library:chat_library::Library::new(window,cx),
            prompt_queue:prompt_queue::QueuePane::new(window,cx),
            shelf:saved_shelf::ShelfPane::new(window,cx),
            reports:reports::ReportPanel::default(),
            checkpoints:checkpoints::CheckpointPane::default(),
            response_actions:Default::default(),
            history_tools:history_tools::HistoryTools::new(window,cx),
            summary: None,
            work,
            finance,
            sites: None,
            spaces_actor,
            spaces: None,
#[cfg(not(feature = "standalone"))]
            full: None,
            selection_warning: false,
        };
        this.load_profile_card(false,cx);
        this.watch_contrast(window,cx);
        this.watch_prompt_timeline(cx);
        this.watch_run_notifications(window,cx);
        #[cfg(feature="standalone")]
        this.start_workspace_tray(window,cx);
        #[cfg(feature = "standalone")]
        this.spaces_actor.restore_sharing(cx);
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.request_native_window_close(window, cx))
                .unwrap_or(true)
        });
        this.read_history(false, window, cx);
        if this.saved.inputs.worker().is_none() {
            this.reveal_selected_chat(window,cx);
        }
        this
    }
    fn busy(&self) -> bool {
        self.handoff_unknown || self.background_writes_active() || self.selected_chat_busy()
    }
    fn busy_with_cli(&self, cli_busy: bool) -> bool {
        self.handoff_unknown || self.settings_routes.policy_writing() || self.document_viewer.is_some() || self.project_preview.active() || self.feedback.is_some() || self.busy_behind_document(cli_busy)
    }
    // A chat reader has its own completion token, but still occupies the same
    // navigation slot as a workspace refresh or a Git selection read.
    pub(super) fn workspace_read_pending(&self) -> bool {
        self.loading || self.git_load.active() || self.chat_library.reader_busy()
    }
    fn busy_behind_document(&self, cli_busy:bool)->bool{
        self.background_chats.recovery_pending || self.workspace_read_pending() || self.import_review.busy() || self.imports.busy()
            || self.chat_library.deleting()
            || self.opening
            || self.history_tools.exporting || self.checkpoints.writing
            || self.customize.pending
            || self.schedule_pane.pending
            || cli_busy
            || self.project_actions.pending
            || self.options.pending
            || self.goal.pending || self.plan.pending
            || self.guidance.pending()
            || self.composer.busy()
            || self.work.is_busy()
            || self.spaces.as_ref().is_some_and(|spaces| spaces.busy())
            || self.sites.as_ref().is_some_and(|sites| sites.ui.busy() || sites.generation.busy() || sites.preview.active() || sites.hosting_busy())
            || self.appearance.writing || self.finance.is_busy()
    }
    fn read_history(&mut self, older: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.read_history_at(older,None,window,cx);
    }
    fn read_history_at(&mut self, older:bool,anchor:Option<String>,window:&mut Window,cx:&mut Context<Self>){
        if self.chat_selection_busy() {
            return;
        }
        self.clear_context_review();
        self.fetch_history_page(older, anchor, window, cx);
    }
    fn browse_project_read_only(&mut self, id: String, destination:Option<(String,Option<String>)>,window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || !self.allow_native_navigation(window, cx)
        {
            return;
        }
        self.section = Section::Code;
        if destination.is_none() && self.saved.sidebar.projects.iter().any(|p|p.id==id) && self.selected.as_ref().is_some_and(|s| s.project_id == id) {
            cx.notify();
            return;
        }
        let profile = self.saved.profile.clone();
        let owner = profile.clone();
        let generation = self.saved.generation.clone();
        let selection = self.selected.clone();
        let requested = id.clone();
        let anchor_task=destination.as_ref().map(|(id,_)|id.clone());
        let find_project=!self.saved.sidebar.projects.iter().any(|p|p.id==id);
        self.loading = true;
        self.status = "Loading saved chats…".into();
        let read = cx.background_executor().spawn(async move {
            let project_page=if find_project {
                let raw=OrdinaryWorker::read_bootstrap_project_page(profile.clone(),Some(&requested),0,None,Instant::now()+READ_BUDGET).ok()??;
                Some(serde_json::from_value::<project_pages::ProjectPage>(raw).ok()?)
            }else{None};
            let tasks=OrdinaryWorker::read_bootstrap_task_page(
                profile, &requested, anchor_task.as_deref(), 0, None, Instant::now() + READ_BUDGET,
            )
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value::<sidebar_pages::Page>(v).ok())?;
            Some((tasks,project_page))
        });
        cx.spawn_in(window, async move |this, cx| {
            let tasks = read.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !Arc::ptr_eq(&owner, &this.saved.profile) || this.saved.generation != generation {
                    return;
                }
                this.loading = false;
                if this.closing || this.selected != selection {
                    cx.notify();
                    return;
                }
                let Some((page,projects)) = tasks.filter(|(p,_)| p.chat_page.project_id==id&&p.tasks.iter().all(|t| t.project_id == id))
                else {
                    this.status = "This version could not read the saved project.".into();
                    cx.notify();
                    return;
                };
                let (task_id,anchor)=if let Some((id,hit))=destination{
                    if !page.tasks.iter().any(|t|t.id==id) {this.status="The selected search result changed. Search again.".into();cx.notify();return;}
                    (Some(id),hit)
                }else{(page.tasks.first().map(|t|t.id.clone()),None)};
                if let Some(projects)=projects{this.saved.sidebar.install_project_page(projects,None);}
                this.saved.sidebar.replace_visible_tasks(page,None);
                this.page_changed=false;
                this.selected = Some(Selection {
                    project_id: id,
                    task_id,
                });
                this.before = None;
                this.messages.clear();
                this.status = "No saved chats in this project.".into();
                this.chat_library.dismiss();
                this.read_history_at(false,anchor,window,cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn browse_task_read_only(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.allow_native_navigation(window, cx) {
            return;
        }
        let Some(row) = self.saved.sidebar.tasks.iter().find(|r| r.id == id) else {
            return;
        };
        self.section = Section::Code;
        self.selected = Some(Selection {
            project_id: row.project_id.clone(),
            task_id: Some(id),
        });
        self.before = None;
        self.messages.clear();
        self.read_history(false, window, cx);
    }
    fn begin_compatibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let group = match self.section {
            Section::Appearance=>Some(ToolGroup::Appearance),
            Section::Work => Some(ToolGroup::Work),
            Section::Finance => Some(ToolGroup::Finance),
            Section::Sites => Some(ToolGroup::Sites),
            Section::Spaces => Some(ToolGroup::Spaces),
            Section::Code | Section::Home | Section::Overview | Section::Imports | Section::RunOptions | Section::PromptShelf | Section::Goal | Section::Guidance | Section::Personal | Section::Profile => None,
        };
        self.open_group(group, window, cx);
    }
    fn open_group(
        &mut self,
        group: Option<ToolGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_destination(group, false, window, cx);
    }
#[cfg(not(feature = "standalone"))]
    fn open_destination(
        &mut self,
        group: Option<ToolGroup>,
        personal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(inputs)=self.saved.inputs.worker().cloned() else {
            self.status="This feature requires the full MuseBench package.".into();
            cx.notify();
            return;
        };
        if self.busy() || self.full.is_some() || !self.allow_native_navigation(window, cx) {
            return;
        }
        if !self.schedule_runtime_allows_handoff(window,cx) { return; }
        if self.finance.pending_csv(cx) {
            self.section = Section::Finance;
            self.status = "Finish the Finance import or clear the pasted text and discard its review before opening the full workspace.".into();
            cx.notify();
            return;
        }
        if self.finance.requires_reopen() {
            self.section = Section::Finance;
            self.status = "Reopen the workspace to verify the last Finance change.".into();
            cx.notify();
            return;
        }
        if self.sites.as_ref().is_some_and(|s| s.ui.unknown) {
            self.section = Section::Sites;
            self.status = "Reopen the workspace to verify the last Sites change.".into();
            cx.notify();
            return;
        }
        if self.spaces.as_ref().is_some_and(|spaces| spaces.ui.unknown) {
            self.section = Section::Spaces;
            self.status = "Reopen the workspace to verify the last Spaces change.".into();
            cx.notify();
            return;
        }
        if self.review_parked_spaces_release(cx) { return; }
        if !self.work.clear() {
            self.section = Section::Work;
            self.status = "Save or explicitly discard the Work draft before continuing.".into();
            cx.notify();
            return;
        }
        let Some(spaces_handoff) = self.spaces_actor.reserve_handoff() else {
            self.status = "Wait for Spaces to finish before opening the full workspace.".into();
            cx.notify();
            return;
        };
        let (sites_worker,sites_token)=match self.sites.as_mut() {
            Some(sites)=>match sites.begin_handoff_release() {
                Ok((worker,token))=>(worker,Some(token)),
                Err(())=>{self.status="The Sites worker is still stopping. Try again after it finishes.".into();cx.notify();return;}
            },
            None=>(None,None),
        };
        if let Some(spaces) = &mut self.spaces { spaces.revoke_for_handoff(); }
        self.close_mobile_listener();
        self.composer.detach();
        self.finance.clear();
        let profile = self.saved.profile.clone();
        let generation = self.saved.generation.clone();
        let root = self.saved.sidebar.active_project_root.clone();
        let original = self.saved.sidebar.active.clone();
        let desired = self.selected.clone();
        self.opening = true;
        self.status = "Closing local Spaces and Sites before opening the full workspace…".into();
        cx.spawn_in(window,async move |this,cx|{
            let (stopped, _spaces_handoff) = cx.background_executor().spawn(async move {
                let spaces_stopped = spaces_handoff.stop_owner();
                let sites_stopped = sites_worker.is_none_or(|worker| worker.join().is_ok());
                (spaces_stopped && sites_stopped, spaces_handoff)
            }).await;
            let permitted=this.update_in(cx,|view,window,cx| {
                let owner=match (&sites_token,&view.sites) {
                    (Some(token),Some(sites))=>sites.owns_handoff_release(token),
                    (None,None)=>true,
                    _=>false,
                };
                let current=view.opening && !view.closing && Arc::ptr_eq(&profile,&view.saved.profile)
                    && view.saved.generation==generation && view.saved.sidebar.active_project_root==root
                    && view.saved.sidebar.active==original && view.selected==desired && owner;
                if !stopped || !current {
                    if let (Some(token),Some(sites))=(&sites_token,&mut view.sites) {
                        sites.finish_handoff_release(token,stopped);
                    }
                    view.opening=false;
                    if !stopped {
                        view.handoff_unknown = true;
                        view.status="Spaces or Sites did not stop cleanly. Reopen the application before continuing.".into();
                        if view.closing { window.remove_window(); }
                    } else if view.closing { window.remove_window(); }
                    else { view.status="The workspace or selection changed. Choose it again.".into(); }
                    cx.notify(); return false;
                }
                view.status="Opening the full workspace…".into();cx.notify();true
            }).unwrap_or(false);
            if !permitted {return;}
            let launch_profile=profile.clone(); let launch_generation=generation.clone();
            let launch_original=original.clone(); let launch_desired=desired.clone();
            let source=cx.background_executor().spawn(async move {
                let worker=OrdinaryWorker::launch_shared(launch_profile,inputs,launch_generation).ok()?;
                let actor=OrdinaryCodeActor::adopt(worker).ok()?;
                let aligned=handoff::align_selection(&actor,launch_original.as_ref(),launch_desired.as_ref());
                Some((actor,aligned))
            }).await;
            let _=this.update_in(cx,|this,window,cx|{
                let owner=match (&sites_token,&this.sites) {
                    (Some(token),Some(sites))=>sites.owns_handoff_release(token),
                    (None,None)=>true,
                    _=>false,
                };
                let current=this.opening && Arc::ptr_eq(&profile,&this.saved.profile)
                    && this.saved.generation==generation && this.saved.sidebar.active_project_root==root
                    && this.saved.sidebar.active==original && this.selected==desired && owner;
                if let (Some(token),Some(sites))=(&sites_token,&mut this.sites) {
                    sites.finish_handoff_release(token,true);
                }
                this.opening=false;
                if !current {
                    drop(source);
                    this.handoff_unknown=true;
                    this.status="The workspace changed during handoff. Reopen it before continuing.".into();
                } else if let Some((actor,aligned))=source {
                    let full=cx.new(|cx|{let mut view=OrdinaryCodeView::new(actor,window,cx);view.show_startup_group(group);if personal {view.show_startup_personal();} view});
                    if this.closing {full.update(cx,|v,cx|v.begin_close(window,cx));}
                    this.selection_warning=!aligned;
                    this.full=Some(full);
                    eprintln!("ordinary-native-startup: full-workspace handoff selection_confirmed={aligned}");
                }else if this.closing {window.remove_window();}
                else{this.status="The full workspace could not start. Saved browsing is available.".into();}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
impl OrdinaryStartupView {
    // These controls are rendered only in the ordinary Code layout.
    fn chat_focus_navigation_open(&self) -> bool {
        self.navigation.reviewing_navigation() || self.chat_library.is_open()
    }

    // This is a window-local layout override. Keep saved sidebar and width preferences intact.
    fn can_toggle_chat_focus(&self) -> bool {
        self.section == Section::Code
            && !self.plan.open()
            && !self.organizing()
            && !self.session_browser_open()
            && !self.gallery.open()
            && !self.workspace_tools_open()
            && !self.context_review_open()
            && !self.project_preview.active()
            && self.document_viewer.is_none()
            && self.feedback.is_none()
            && (self.chat_focus || !self.chat_focus_navigation_open())
    }

    fn chat_focus_active(&self) -> bool {
        self.chat_focus && self.can_toggle_chat_focus() && !self.chat_focus_navigation_open()
    }

    fn chat_focus_label(&self) -> &'static str {
        if self.chat_focus { "Exit focus mode" } else { "Enter focus mode" }
    }

    fn toggle_chat_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_toggle_chat_focus() || native_composition()
            || self.composer.composing(window, cx) || self.prompt_queue.composing(window, cx)
        {
            return;
        }
        self.chat_focus = !self.chat_focus;
        if !self.chat_focus_navigation_open()
            && !self.composer.focus_input(cx).is_some_and(|input| input.contains_focused(window, cx))
        {
            self.keyboard.history.focus(window, cx);
        }
        cx.notify();
    }
}

impl Render for OrdinaryStartupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut integrated = false;
        let body = self.render_workspace(window, cx, &mut integrated);
        if !cfg!(all(windows, feature="standalone")) || integrated || window.is_fullscreen() {
            return body;
        }
        // Modal and preview routes replace the whole workspace, including its toolbar.
        div().size_full().flex().flex_col().bg(cx.theme().background)
            .child(window_caption(window, cx))
            .child(div().flex().flex_1().min_h_0().child(body)).into_any_element()
    }
}

// Use native hit testing for drag, Snap layouts, double-click, and WM_CLOSE.
// In particular, closing must still pass through the application's close guard.
fn window_caption(window: &Window, cx: &App) -> Div {
    let maximized = window.is_maximized();
    let caption = div().flex().items_center().flex_shrink_0().h(px(32.)).w_full()
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag));
    let mut controls = div().flex().items_center().flex_shrink_0().mr(px(5.))
        .rounded(px(10.)).bg(cx.theme().muted.opacity(0.62))
        .border_1().border_color(cx.theme().border.opacity(0.6));
    for (id, label, glyph, area) in [
        ("window.minimize", "Minimize", "\u{E921}", WindowControlArea::Min),
        ("window.zoom", if maximized {"Restore"} else {"Maximize"}, if maximized {"\u{E923}"} else {"\u{E922}"}, WindowControlArea::Max),
        ("window.close", "Close", "\u{E8BB}", WindowControlArea::Close),
    ] {
        controls = controls.child(div().id(id).role(Role::Button).aria_label(label)
            .window_control_area(area).flex().items_center().justify_center()
            .w(px(38.)).h(px(26.)).rounded(px(9.)).font_family("Segoe MDL2 Assets").text_size(px(10.))
            .hover(move |s| if id == "window.close" {s.bg(rgb(0xc93646)).text_color(rgb(0xffffff))}
                else {s.bg(rgba(0x378bff32)).text_color(rgb(0x529fff))})
            .child(glyph));
    }
    caption.child(controls)
}

impl OrdinaryStartupView {
    fn render_workspace(&mut self, window:&mut Window, cx:&mut Context<Self>, integrated: &mut bool) -> AnyElement {
        self.reconcile_live_voice(window, cx);
        // Overlay render paths return before the regular control frame is built.
        if self.opening || self.closing || self.feedback.is_some()
            || self.document_viewer.is_some() || self.has_full_view()
        {
            self.app_control.suspend_document_frame();
        }
        self.sync_connected_text(cx);
        self.retire_stale_project_backups();
        if self.section != Section::Finance { self.finance.dismiss_csv_preview(); }
        self.retire_stale_legacy_link();
        self.cancel_stale_narration();
        if self.section != Section::Work { self.work.revoke_transfer(); }
        self.sync_browser_handoff(window, cx);
        #[cfg(feature = "standalone")]
        if (self.section != Section::Personal || self.feedback.is_some() || self.opening
            || self.closing || self.project_preview.active() || self.document_viewer.is_some())
            && !self.personal_browser.suspend_for_overlay(cx)
        {
            self.app_control.suspend_document_frame();
            return div().id("personal-overlay-drain").size_full().p_3().role(Role::Status)
                .child("Waiting for the Personal browser to finish hiding or closing.")
                .into_any_element();
        }
        #[cfg(feature = "standalone")]
        if self.palette.is_some() {
            if self.palette_available(cx) {
                self.app_control.suspend_document_frame();
                return self.render_palette(cx);
            }
            self.dismiss_palette(window, cx);
        }
        if self.feedback.is_some() { return self.render_local_feedback(cx); }
        self.reconcile_temporary_chat();
        self.reconcile_chat_find(window, cx);
        self.reconcile_gallery();
        self.reconcile_workspace_tools();
        #[cfg(feature="standalone")]
        self.reconcile_session_browser(cx);
        self.check_response_owner();
        self.reconcile_composer_prediction(cx);
        self.try_auto_preview(window, cx);
        if self.imports_visible && self.section != Section::Imports {
            self.imports.leave();
            self.import_review.leave();
        }
        self.imports_visible = self.section == Section::Imports;
        #[cfg(feature="standalone")]
        {
            let show_personal = self.section == Section::Personal && !self.opening && !self.closing
                && self.feedback.is_none() && !self.project_preview.active() && self.document_viewer.is_none();
            if show_personal {
                self.personal_browser.show_section(true, cx);
            } else if !self.personal_browser.suspend_for_overlay(cx) {
                self.app_control.suspend_document_frame();
                return div().id("personal-overlay-drain").size_full().p_3().role(Role::Status)
                    .child("Waiting for the Personal browser to finish hiding or closing.")
                    .into_any_element();
            }
        }
        if self.project_preview.active() {
            self.app_control.suspend_document_frame();
            return self.render_project_preview(window,cx);
        }
        if self.document_viewer.is_some() { self.poll_document_html(window,cx);return self.render_document_preview(cx); }
        self.local_cli.retire_disconnected_access();
        self.customize.reset_search_if_needed(window,cx);

#[cfg(not(feature = "standalone"))]
        if let Some(full) = self.full.as_ref() {
            if !self.selection_warning {
                return full.clone().into_any_element();
            }
            return div().size_full().flex().flex_col().gap_2().p_3()
                .child(div().id("ordinary.native.selection.status").role(Role::Status).child("The selected chat changed. The full workspace will show the current selection."))
                .child(Button::new("ordinary.native.current").label("Show current workspace").on_activate(false,cx.listener(|this,_,_,cx|{this.selection_warning=false;cx.notify();}))).into_any_element();
        }
        if self.opening {
            return div()
                .id("ordinary.native.opening")
                .size_full()
                .p_3()
                .role(Role::Status)
                .aria_label(self.status.clone())
                .child(self.status.clone())
                .into_any_element();
        }
        if self.section == Section::Code && !self.workspace_read_pending() {
            self.ensure_composer(window, cx);
        }
        self.finish_sidebar_switch(window, cx);
        let busy = self.busy();
        if !busy { self.remember_workspace_visit(); }
        let selection_busy=self.chat_selection_busy();
        let frame = self.control_frame(window, cx);
        self.prepare_sidebar_chat_focus(cx);
        let width = window.viewport_size().width;
        let compatibility = self.saved.inputs.worker().is_some();
        if !compatibility {
            match self.section {
                Section::Code | Section::Home | Section::Overview => self.personal_product=false,
                Section::Personal | Section::Work | Section::Finance => self.personal_product=true,
                _ => {}
            }
        }
        self.animate_workspace(window,cx);
        let settings_page = !compatibility && matches!(self.section,Section::Appearance|Section::Profile);
        let show_sidebar = !settings_page && !self.chat_focus_active() && !self.appearance.collapsed();
        #[cfg(feature="standalone")]
        let show_sidebar = show_sidebar && !(self.section == Section::Personal && self.personal_browser.browser_focus);
        let rail = show_sidebar && !compatibility;
        // Saving a chat selection locks navigation, but isn't a request to show workspace tools.
        let switching_chat = !compatibility && self.section == Section::Code && self.navigation.switching_chat;
        let welcome = !compatibility && self.section == Section::Code
            && (self.selected.is_none() || self.welcome_open)
            && (switching_chat || (!self.chat_focus_navigation_open() && !self.navigation.recent_open()))
            && !self.chat_focus_active() && !self.chat_find_open();
        // Keep the conversation stable through intermediate window widths.
        let sidebar_width = if compatibility {if width < px(840.) {px(212.)} else {px(276.)}}
            else { (width * 0.225).clamp(px(212.),px(276.)) };
        let workspace_width = if show_sidebar { width - sidebar_width } else { width };
        let brand = if rail {
            let compact = sidebar_width < px(240.);
            let mut tools = div().flex().w_full().items_center().gap(px(if compact { 1. } else { 4. }))
                .child(self.sidebar_visibility_button(cx))
                .child(self.workspace_history_controls(cx));
            #[cfg(feature="standalone")]
            { tools = tools.child(self.palette_button(cx)); }
            div().flex().flex_col().gap_2().pb_2()
                .child(tools.child(div().flex_1()).child(self.product_switch(busy, compact, cx)))
                .child(self.product_wordmark(compact, cx))
        } else {
            div().flex().items_center().justify_between().gap_1().pb_2()
                .child(self.sidebar_visibility_button(cx))
                .child("MuseBench")
                .children(show_sidebar.then(||self.workspace_history_controls(cx)))
        };
        let mut sidebar = div()
            .id("ordinary.projects.scroll")
            .track_scroll(&self.keyboard.sidebar_scroll)
            .track_focus(&self.keyboard.sidebar)
            .role(Role::Group)
            .aria_label("Projects and chats")
            .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
            .w_full().flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .overflow_y_scroll();
        let header = div().flex_shrink_0().px_2().pt_2().child(brand)
            .children(rail.then(|| self.workspace_rail(&frame, busy, welcome, cx)));
        #[cfg(feature="standalone")]
        if rail && self.personal_product { sidebar=sidebar.children(self.meta_chats(busy,cx)); }
        if !rail || !self.personal_product {
        sidebar=self.sidebar_drag_scroll(sidebar,cx);
        for group in self.group_order() {
        if group != 2 {
            sidebar = self.render_collection(group,sidebar,selection_busy,cx);
            continue;
        }
        let collapsed = self.projects_collapsed;
        let projects = Button::new("ordinary.native.projects.heading").ghost().w_full().h(px(30.)).px_2()
            .accessibility_label(if collapsed { "Expand Projects" } else { "Collapse Projects" })
            .child(workspace_rail::section_label("Projects", !collapsed, cx))
            .on_activate(false,cx.listener(|v,_,_,cx|{v.projects_collapsed = !v.projects_collapsed;cx.notify();}));
        let create = Button::new("ordinary.sidebar.create-project").ghost().icon(ShellIcon::Plus)
            .w(px(28.)).h(px(28.)).accessibility_label("Create project").tooltip("Create project")
            .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
            .on_activate(busy || self.navigation.reviewing_navigation(), cx.listener(|v,_,w,cx|{
                if v.show_sidebar_projects(w,cx) {
                    v.navigation.show_new_project(w,cx);
                }
            }));
        sidebar=sidebar.child(div().flex().items_center().gap_1()
            .child(div().flex_1().min_w_0().child(self.group_heading(group, div().child(projects), cx)))
            .child(create));
        if !collapsed {
        sidebar=self.project_page_controls(sidebar,self.chat_selection_busy(),cx);
        for project in &self.saved.sidebar.projects {
            let id = project.id.clone();
            let active_project = self.section == Section::Overview && self.overview.project == id;
            let label = if active_project {
                format!("{} (selected)", project.name)
            } else {
                project.name.clone()
            };
            let new_id = id.clone();
            let add_label = format!("New chat in {}", project.name);
            let project_row=div().flex().w_full().items_center().gap_1()
                .child(self.expand_project_button(project,selection_busy,cx))
                .child(div().flex_1().min_w_0().child(
                Button::new(SharedString::from(format!("ordinary.project.{id}")))
                    .ghost().w_full().px_1().h(px(32.))
                    .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
                    .accessibility_label(label)
                    .child(div().w_full().min_w_0().flex().justify_start()
                        .text_color(if active_project { cx.theme().primary } else { cx.theme().foreground })
                        .child(div().min_w_0().truncate().child(project.name.clone())))
                    .on_activate(
                        selection_busy,
                        cx.listener(move |this, _, window, cx| {
                            this.navigate_saved(navigation::Action::Project(id.clone()),window,cx)
                        }),
                    ),
            )).child(Button::new(SharedString::from(format!("ordinary.project.new-chat.{new_id}")))
                .ghost().icon(ShellIcon::Plus).w(px(28.)).h(px(28.)).flex_none()
                .accessibility_label(add_label.clone()).tooltip(add_label)
                .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
                .on_activate(selection_busy, cx.listener(move |view, _, window, cx| {
                    if view.saved.sidebar.projects.iter().any(|row| row.id == new_id) {
                        view.new_project_chat(&new_id, window, cx);
                    }
                })));
            sidebar=sidebar.child(self.sidebar_key_row(musebench_platform::ordinary_profile::SidebarSection::Projects,
                project.id.clone(),project.id.clone(),project.name.clone(),None,project_row,cx));
            sidebar=self.render_expanded_project(sidebar,project,selection_busy,cx);
        }
        }
        }
        sidebar=sidebar.child(self.background_chat_controls(cx));
        } else if !self.navigation_owners().is_empty() {
            sidebar=sidebar.child(self.background_chat_controls(cx));
        }
        let sidebar = div().w(sidebar_width).flex_shrink_0().min_h_0().flex().flex_col()
            .bg(cx.theme().sidebar).text_color(cx.theme().sidebar_foreground)
            .border_r_1().border_color(cx.theme().sidebar_border)
            .child(header).child(sidebar)
            .children(rail.then(|| self.sidebar_account(busy, cx)));
        let mut tabs = div().flex().items_center().flex_wrap().gap_1()
            .flex_shrink_0().w_full().pb_2().border_b_1().border_color(cx.theme().border);
        if !show_sidebar {
            tabs = tabs.child(self.sidebar_visibility_button(cx)).child(self.workspace_history_controls(cx));
        }
        let focused = self.chat_focus_active();
        let compact = self.section == Section::Code && !welcome && !focused && !compatibility
            && self.selected.as_ref().is_some_and(|s| s.task_id.is_some())
            && (switching_chat || (!self.chat_focus_navigation_open() && !self.navigation.recent_open()));
        let chat_header = compact && rail;
        let tools_button = |expanded: bool, cx: &mut Context<Self>| {
            let label = if expanded { "Hide options" } else { "Chat options" };
            let button = Button::new("ordinary.chat.tools.toggle").ghost()
                        .icon(if expanded { ShellIcon::X } else { ShellIcon::Ellipsis })
                        .accessibility_label(label).tooltip("Files, plans, approvals and queued prompts")
                        .selected(expanded)
                        .on_activate(false, cx.listener(|view, _, _, cx| {
                            view.chat_tools_expanded = !view.chat_tools_expanded;
                            view.keyboard.tools_scroll.set_offset(point(px(0.), px(0.)));
                            cx.notify();
                        }));
            button
        };
        if !rail && !compatibility && !focused {
            tabs = tabs.child(self.product_wordmark(true, cx)).child(self.product_switch(busy, true, cx));
            #[cfg(feature="standalone")]
            { tabs = tabs.child(self.palette_button(cx)); }
        } else if !rail {
        tabs = tabs.child(self.code_home_button(busy, cx));
        #[cfg(feature = "standalone")]
        { tabs = tabs.child(self.palette_button(cx)); }
        for &(group, id, label) in TOOL_GROUPS.iter().filter(|_| compatibility) {
            if matches!(group, ToolGroup::Finance | ToolGroup::Appearance | ToolGroup::Sites | ToolGroup::Spaces | ToolGroup::Workflows) {
                continue;
            }
            tabs = tabs.child(Button::new(id).label(format!("Show {label}")).on_activate(
                busy,
                cx.listener(move |this, _, window, cx| this.open_group(Some(group), window, cx)),
            ));
        }
        tabs=tabs.children(self.mobile_sharing_control(cx));
        tabs = tabs.child(div().w(px(1.)).h(px(18.)).mx_1().bg(cx.theme().border));
        let destinations = [
            (Section::Work, "ordinary.tools.work", "Work library", ShellIcon::BriefcaseBusiness),
            (Section::Finance, "ordinary.tools.finance", "Finance", ShellIcon::ChartNoAxesCombined),
            (Section::Sites, "ordinary.tools.sites", "Sites", ShellIcon::Globe),
            (Section::Spaces, "ordinary.tools.spaces", "Spaces", ShellIcon::Layers),
        ];
        for (section, id, name, icon) in destinations.into_iter().chain((!compatibility).then_some((
            Section::Personal, "ordinary.startup.personal", "Personal", ShellIcon::NotebookPen,
        ))).chain([(Section::Appearance, "ordinary.tools.appearance", "settings", ShellIcon::Settings)]) {
            let settings = section == Section::Appearance;
            if settings { tabs = tabs.child(div().flex_1()); }
            let label = name;
            let label = format!(
                "{} {label}",
                if self.section == section {
                    "Hide"
                } else {
                    "Show"
                }
            );
            let tab_busy = busy && (section != Section::Appearance || self.billing_activity_blocks_navigation(cx));
            let mut tab = Button::new(id).ghost().icon(icon)
                .accessibility_label(label.clone()).tooltip(label.clone()).selected(self.section == section);
            if !settings && workspace_width >= px(875.) {
                tab = tab.label(name);
            }
            let tab = tab.on_activate(
                tab_busy,
                cx.listener(move |this, _, window, cx| {
                    if section == Section::Appearance && this.section == section { this.close_settings_route(window,cx); return; }
                    let target = if this.section == section { Section::Code } else { section };
                    this.navigate_local_section(target, window, cx);
                }),
            );
            tabs = tabs.child(frame.button(tab, id, label, tab_busy, self.section == section));
        }
        tabs = tabs.child(self.profile_button(busy, cx));
        if self.saved.inputs.worker().is_some() {
            tabs=tabs.child(Button::new("ordinary.startup.personal").label("Open Personal / Meta (offline)").on_activate(
                busy,cx.listener(|this,_,window,cx|this.open_destination(None,true,window,cx)),
            ));
            tabs = tabs.child(
            Button::new("ordinary.native.full")
                .label("Open full workspace")
                .on_activate(
                    busy,
                    cx.listener(|this, _, w, cx| this.begin_compatibility(w, cx)),
                ),
        ); }
        } else {
            tabs = div().w_full().min_w_0().flex().items_center().justify_end().gap_1().flex_shrink_0();
            if !chat_header && cfg!(all(windows, feature="standalone")) {
                tabs = tabs.child(div().flex_1().h(px(26.)).window_control_area(WindowControlArea::Drag));
            }
            if chat_header {
                let title = self.selected.as_ref().and_then(|s| s.task_id.as_ref())
                    .and_then(|id| self.saved.sidebar.known_tasks().find(|r| &r.id == id))
                    .map(|r| r.title.clone()).unwrap_or_else(|| "Chat".into());
                if let Some(active) = self.selected.clone() {
                    let project=self.saved.sidebar.projects.iter().find(|p|p.id==active.project_id)
                        .map(|p|p.name.clone()).unwrap_or_else(||"Project".into());
                    let mut hub=Button::new("ordinary.chat.project-hub").ghost().rounded_full().icon(ShellIcon::FolderOpen)
                        .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
                        .tooltip(format!("Open {project}")).accessibility_label(format!("Open project {project}"));
                    if workspace_width>=px(730.) {
                        hub=hub.child(div().max_w(px(158.)).truncate().text_sm().text_color(cx.theme().muted_foreground)
                            .child(project));
                    }
                    tabs = tabs.child(hub
                        .on_activate(busy, cx.listener(move |v, _, w, cx| {
                            if v.selected.as_ref() == Some(&active) {
                                v.open_project_overview(active.project_id.clone(), w, cx);
                            }
                        })));
                }
                if workspace_width>=px(730.) {tabs=tabs.child(div().text_color(cx.theme().muted_foreground).mr_1().child("/"));}
                tabs = tabs.child(div().id("ordinary.chat.heading").role(Role::Heading).window_control_area(WindowControlArea::Drag)
                    .flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD).text_size(px(17.))
                    .aria_label(format!("Selected chat: {title}")).child(title));
                if self.room_available() && !self.room_visible() && !self.chat_tools_expanded {tabs=tabs.child(self.room_button(cx));}
                if self.chat_tools_expanded { tabs = tabs.child(tools_button(true, cx)); }
            }
            tabs = tabs.children(self.mobile_sharing_control(cx));
            if compact && !self.room_visible() {
                tabs = tabs.child(self.summary_button(cx));
            }
        }
        if !welcome && (focused || self.chat_tools_expanded) && self.can_toggle_chat_focus() {
            let id = "ordinary.chat.focus-mode";
            let label = self.chat_focus_label();
            let toggle = Button::new(id).ghost().icon(ShellIcon::PanelLeft)
                .accessibility_label(label).tooltip(label).on_activate(
                false, cx.listener(|this, _, window, cx| this.toggle_chat_focus(window, cx)),
            );
            if focused {
                tabs = div().flex().flex_shrink_0();
            }
            tabs = tabs.child(frame.button(toggle, id, label.into(), false, focused));
        }
        self.keyboard.sync_focus_section(self.section);
        let native_focus_label = self.native_section_focus_label();
        let tabs = if native_focus_label.is_some() {
            tabs.id("ordinary.workspace.section.navigation")
                .track_focus(&crate::accessibility::tab_target(&self.keyboard.section_navigation, true))
                .role(Role::Group).aria_label("Workspace navigation")
                .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
                .into_any_element()
        } else { tabs.into_any_element() };
        let tabs = if cfg!(all(windows,feature="standalone")) && !settings_page && !window.is_fullscreen() {
            *integrated = true;
            div().w_full().flex().items_start().flex_shrink_0()
                .child(div().min_w_0().flex_1().child(tabs))
                .child(div().flex_shrink_0().w(px(192.)).mr(px(-12.)).mt(px(-12.)).child(window_caption(window, cx)))
                .into_any_element()
        } else {tabs};
        let mut content = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .children((!settings_page).then_some(tabs))
            .children((!matches!(self.status.as_str(), "Loading saved chats…" | "Loading saved messages…"
                | "Updating the saved workspace…" | "Saved workspace" | "Saved messages" | "No saved messages in this chat." | "Saved workspace updated.")).then(||
                div()
                    .text_color(cx.theme().muted_foreground)
                    .id("ordinary.code.status")
                    .role(Role::Status)
                    .aria_label(self.status.clone())
                    .child(self.status.clone())
            ));
        if self.schedule_runtime.present() { content=content.child(self.schedule_runtime_controls(busy,cx)); }
        if let Some(review) = self.chat_image_approval(cx) { content = content.child(review); }
        if let Some(review) = self.discovery_approval(cx) { content = content.child(review); }
        if let Some(review) = self.desktop_read_controls(cx) { content = content.child(review); }
        let section_focus = self.keyboard.section_content.clone();
        let ring = cx.theme().ring;
        let wrap_native_section = |body: AnyElement| -> AnyElement {
            if let Some(label) = native_focus_label {
                div().id("ordinary.workspace.section.content").track_focus(&crate::accessibility::tab_target(&section_focus, true))
                    .role(Role::Group).aria_label(label).focus_visible(|style| style.border_1().border_color(ring))
                    .flex_1().min_h_0().min_w_0().flex().flex_col().child(body).into_any_element()
            } else { body }
        };
        match self.section {
            Section::Home if !compatibility => content=content.child(self.render_welcome(window,cx).into_any_element()),
            Section::Home => content = content.child(wrap_native_section(self.render_code_directory(cx).into_any_element())),
            Section::Overview => content = content.child(wrap_native_section(self.render_project_overview(cx).into_any_element())),
            Section::Imports if self.import_review.open() => content = content.child(self.render_import_review(cx)),
            Section::Imports => content = content.child(self.render_imports(window, cx)),
            Section::RunOptions=>content=content.child(wrap_native_section(self.render_run_options(busy,cx).into_any_element())),
            Section::Work if self.studio.open => content=content.child(wrap_native_section(self.studio_view(window,cx).into_any_element())),
            Section::Work => content = content.child(wrap_native_section(self.work.render(window,cx, compatibility).into_any_element())),
            Section::Personal => content = content.child(self.render_personal_destinations(window,cx)),
            Section::Profile => {
                content=content.child(div().flex().items_center().justify_between().px_3()
                    .child(Button::new("ordinary.profile.account").ghost().icon(ShellIcon::ChevronLeft).label("Settings")
                        .on_activate(busy,cx.listener(|v,_,w,cx|{v.settings_overview(w,cx);})))
                    .child(Button::new("ordinary.profile.dismiss").ghost().icon(ShellIcon::X).accessibility_label("Close profile")
                        .on_activate(busy,cx.listener(|v,_,w,cx|{
                            if !v.move_workspace_history(false,w,cx) { v.navigate_local_section(Section::Code,w,cx); }
                        }))))
                    .child(wrap_native_section(self.render_profile_activity(busy,cx).into_any_element()));
            }
            Section::PromptShelf=>content=content.child(wrap_native_section(self.render_saved_shelf(busy,cx).into_any_element())),
            Section::Goal=>content=content.child(wrap_native_section(self.render_goal(cx).into_any_element())),
            Section::Guidance=>content=content.child(wrap_native_section(self.render_guidance(cx).into_any_element())),
            Section::Appearance => content=content.child(wrap_native_section(self.render_settings_route(&frame,busy,cx).into_any_element())),
            Section::Finance => content = content.child(wrap_native_section(self.finance.render(cx, compatibility).into_any_element())),
            Section::Sites => content = content.child(wrap_native_section(self.render_sites(window,cx).into_any_element())),
            Section::Spaces => content = content.child(wrap_native_section(self.render_spaces(window,cx).into_any_element())),
            Section::Code if self.plan.open() => content=content.child(self.render_plan(cx)),
            Section::Code if self.organizing() => content=content.child(self.render_organizer(busy,cx)),
            #[cfg(feature="standalone")]
            Section::Code if self.session_browser_open() => content=content.child(self.render_session_browser(cx)),
            Section::Code if self.gallery.open() => content=content.child(self.render_gallery(cx)),
            Section::Code if self.workspace_tools_open() => content=content.child(self.render_workspace_tools(cx)),
            Section::Code if self.context_review_open() => content=content.child(self.render_context_review(window,cx)),
            Section::Code if !compatibility && self.chat_library.is_open()
                && (switching_chat || !self.navigation.reviewing_navigation()) && self.navigation_owners().is_empty() => {
                content = content.child(div().id("ordinary.chat-library.page")
                    .track_focus(&crate::accessibility::tab_target(&self.keyboard.tools, true)).flex_1().min_h_0().overflow_y_scroll()
                    .child(div().flex().justify_center().px_3().py_4()
                        .child(div().w_full().min_w_0().max_w(px(820.)).child(self.render_chat_library(busy,cx)))));
            }
            Section::Code if !compatibility && self.navigation.linked.from_hub() => {
                content = content.child(self.project_side_review(self.chat_selection_busy(),cx));
            }
            Section::Code if !compatibility && self.navigation.creation_open()
                && !self.chat_focus_active() && self.navigation_owners().is_empty() => {
                content = content.child(self.render_creation_page(busy, cx));
            }
            #[cfg(all(test,feature="standalone",debug_assertions))]
            Section::Code if self.sample_office.is_some()=>content=content.child(self.sample_room(self.sample_office.unwrap(),cx)),
            Section::Code if welcome => content = content.child(self.render_welcome(window, cx)),
            Section::Code if self.room_visible()=>content=content.child(self.room_view(cx)),
            Section::Code => {
                // Keep several transcript lines and the draft available on a compact window.
                let tools_height = (f32::from(window.viewport_size().height) - 600.).clamp(72., 240.);
                let tools = div()
                    .id(if focused { "ordinary.code.focus-tools" } else { "ordinary.code.chat-tools" })
                    .role(Role::Group)
                    .aria_label("Chat tools")
                    .track_focus(&crate::accessibility::tab_target(&self.keyboard.tools, true))
                    .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
                    .flex_shrink_0()
                    .max_h(px(tools_height))
                    .overflow_y_scroll();
                // Compact chat keeps live requests, stop actions and the queue in
                // view. Navigation reviews must remain reachable even when opened
                // from a keyboard shortcut or the sidebar.
                let tools = if compact && !rail {
                    tools.child(tools_button(self.chat_tools_expanded, cx))
                } else { tools };
                let tools = if focused || switching_chat || (compact && !self.chat_tools_expanded) {
                    // Keep turn status, stop actions, live approvals and background requests reachable.
                    #[cfg(feature="standalone")]
                    let tools = if self.session_browser_retained() {
                        tools.children(self.session_browser_button(cx))
                    } else {
                        tools
                    };
                    tools.child(div().flex().flex_wrap().items_center().gap_2()
                        .child(self.cli_controls(busy,cx))
                        .children((!self.chat_find_open()).then(||self.reply_comparison_panel(cx)).flatten())
                        .children((self.temporary_chat.open() || self.temporary_chat.busy())
                            .then(|| self.temporary_chat_controls(cx)))
                        .children((focused || !show_sidebar).then(||self.background_chat_controls(cx)))
                        .child(self.render_prompt_queue(busy,cx)))
                } else {
                    tools.track_scroll(&self.keyboard.tools_scroll).child(div().flex().flex_wrap().items_start().gap_2()
                        .child(self.document_viewer_button(busy,cx))
                        .child(self.project_document_button(busy,cx))
                        .child(self.project_preview_button(busy,cx))
                        .child(self.gallery_toggle(cx))
                        .children(self.session_browser_button(cx))
                        .child(self.saved_schedule_controls(busy,cx))
                        .child(self.activity_inbox_controls(busy,window,cx))
                        .child(self.context_usage_controls(cx))
                        .child(self.tool_activity_controls(cx))
                        .child(self.run_report_controls(cx))
                        .child(self.cli_controls(busy,cx))
                        .child(self.temporary_chat_controls(cx))
                        .child(self.guidance_buttons(busy,cx))
                        .child(self.goal_button(busy,cx))
                        .child(self.plan_button(busy,cx))
                        .child(self.run_options_button(busy,cx))
                        .child(self.refresh_files_controls(busy,cx))
                        .child(self.project_lesson_controls(busy,cx))
                        .child(self.project_action_controls(busy,cx))
                        .child(self.render_saved_navigation(busy,cx))
                        .child(self.render_chat_library(busy,cx))
                        .children((!self.chat_find_open()).then(|| self.saved_history_controls(busy,cx)))
                        .child(self.saved_report_controls(cx))
                        .child(self.checkpoint_controls(busy,cx))
                        .child(self.render_prompt_queue(busy,cx))
                        .child(self.saved_shelf_button(busy,cx)))
                };
                content=content.child(tools);
                let reviewing=compact && !self.chat_tools_expanded && self.summary_diff_visible() && !self.chat_find_open();
                if self.chat_find_open() {
                    content=content.child(div().id("ordinary.code.find-panel")
                        .role(Role::Group).aria_label(if self.history_tools.share_private() {"Share chat preview"} else {"Search this chat"})
                        .track_focus(&crate::accessibility::tab_target(&self.keyboard.find, true))
                        .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
                        .max_h(px(if self.history_tools.share_private() {340.} else {180.})).flex_shrink_0().overflow_y_scroll()
                        .child(self.saved_history_controls(busy,cx)));
                }
                if let Some(selected) = self
                    .selected
                    .as_ref()
                    .and_then(|s| s.task_id.as_ref())
                    .and_then(|id| self.saved.sidebar.known_tasks().find(|r| &r.id == id))
                    .filter(|_| !chat_header)
                {
                    let label = format!("Selected chat: {}", selected.title);
                    content = content.child(
                        div()
                            .id("ordinary.chat.heading")
                            .role(Role::Heading)
                            .font_weight(FontWeight::SEMIBOLD).text_size(px(18.))
                            .aria_label(label)
                            .child(selected.title.clone()),
                    );
                }
                let live_rows = self.sync_reply_rows(window, cx);
                let starter_only = self.messages.len() == 2 && self.has_starter_pair();
                let empty_chat = !live_rows && self.selected.is_some() && self.before.is_none()
                    && self.after.is_none() && !self.at_search_hit
                    && (starter_only || (self.messages.is_empty() && (self.status == "No saved messages in this chat."
                        || self.opening_chat_editor())));
                let following=self.history_viewport.state.is_following_tail();
                let show_follow=!empty_chat && (live_rows || !self.messages.is_empty()) && !self.at_search_hit && self.after.is_none()
                    && (!following || self.chat_tools_expanded);
                let owner=self.selected.clone();
                let follow_label = if following { "Pause auto-scroll" } else { "Jump to latest" };
                let follow = div().absolute().bottom(px(8.)).right(px(12.)).rounded_full()
                    .bg(cx.theme().background).border_1().border_color(cx.theme().border).shadow_sm()
                    .child(Button::new("ordinary.history.follow").ghost().size(px(32.)).rounded_full()
                        .icon(if following { ShellIcon::Pause } else { ShellIcon::ChevronDown })
                        .accessibility_label(follow_label).tooltip(follow_label)
                        .on_activate(false,cx.listener(move|v,_,_,cx|{
                            if v.selected == owner && v.after.is_none() && !v.at_search_hit
                                && v.history_viewport.state.item_count() > 0 {
                                v.history_viewport.set_reading_pause(following);
                                cx.notify();
                            }
                        })));
                let mut history = div()
                    .id("ordinary.history.scroll")
                    .track_focus(&crate::accessibility::tab_target(&self.keyboard.history, true))
                    .on_key_down(cx.listener(|view, event, w, cx| view.history_scroll_key(event, w, cx)))
                    .role(Role::Group)
                    .aria_label("Chat history")
                    .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .relative()
                    .overflow_hidden();
                if let Some(delta) = self.history_viewport.entrance(
                    Instant::now(), self.motion.animate_activity && !reviewing,
                ) {
                    history = history.top(px(3. * delta)).opacity(1. - 0.18 * delta);
                    window.request_animation_frame();
                }
                if self.at_search_hit || self.after.is_some() {
                    history=history.child(Button::new("ordinary.saved.history-latest").label("Show latest messages")
                        .on_activate(busy,cx.listener(|this,_,w,cx|this.show_latest_saved_history(w,cx))));
                }
                if self.before.is_some() {
                    let count=format!("{} saved messages loaded",self.messages.len());
                    history=history.aria_label(count);
                    history = history.child(
                        Button::new("ordinary.history.more")
                            .label("Load earlier messages")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, w, cx| this.read_history(true, w, cx)),
                            ),
                    );
                }
                let weak=cx.entity().downgrade();
                // A preference write retains this editor and its position.
                let ready = self.composer.preview_ready(&self.selected);
                let keep_layout = self.composer.saving_control_for(&self.selected) || self.opening_chat_editor();
                let start = !reviewing && empty_chat && (ready || keep_layout) && !self.chat_tools_expanded && !self.chat_find_open()
                    && !self.local_cli.connected_muse() && (!self.local_cli.preview_blocked() || self.composer_access_current())
                    && !self.composer.speech_recording() && !self.composer.reviewing_close()
                    && window.viewport_size().height >= px(520.);
                if ready && !busy && self.focus_new_chat.take().is_some_and(|owner| self.selected.as_ref() == Some(&owner))
                    && !self.chat_find_open() && !self.chat_tools_expanded && window.is_window_active()
                    && (window.focused(cx).is_none() || self.keyboard.sidebar.contains_focused(window,cx)
                        || self.keyboard.history.contains_focused(window,cx))
                {
                    if let Some(input) = self.composer.focus_input(cx) { input.focus(window, cx); }
                }
                if start {
                    history = history.child(div().flex_1().flex().items_end().justify_center().pb_4()
                        .child(div().text_size(px(26.)).text_center().font_weight(FontWeight::MEDIUM)
                            .child("What would you like to build?")));
                } else if !reviewing && !empty_chat {
                history=history.child(div().flex().flex_1().min_h(px(64.))
                    .child(div().min_w_0().flex_1().h_full().child(
                    list(self.history_viewport.state.clone(),move|index,_,cx|{
                        weak.update(cx,|this,cx|{
                            this.transcript_row(index,cx)
                        }).unwrap_or_else(|_|div().into_any_element())
                    }).size_full()
                )));
                }
                if show_follow { history = history.child(follow); }
                if self.after.is_some(){
                    history=history.child(Button::new("ordinary.history.newer").label("Load newer messages").on_activate(busy,cx.listener(|this,_,w,cx|this.newer_saved_history(w,cx))));
                }
                let conversation=div().flex_1().min_h_0().min_w_0().w_full().max_w(px(if reviewing || self.appearance.wide(){1080.}else{800.}))
                    .flex().flex_col().child(if reviewing { self.quick_review_panel(cx).into_any_element() } else { history.into_any_element() }).children(self.chat_dispatch(window, cx)).children((!live_rows && !self.activity_in_history()).then(||self.transcript_activity(cx)).flatten()).children(self.inline_send_feedback(cx))
                    .child(div().relative().flex().flex_col().flex_shrink_0().w_full()
                        .child(self.render_composer(busy,window,cx))
                        .children(self.composer_access_card(window,cx).map(|card|
                            div().absolute().bottom(relative(1.)).left_0().right_0()
                                .occlude().child(card.shadow_lg()))))
                    .children(start.then(||div().flex_1().min_h_0()
                        .children(self.chat_starters(busy,workspace_width,window,cx))));
                let docked_summary=compact && self.summary_visible() && workspace_width>=px(912.);
                let room=workspace_width-if docked_summary{px(296.)}else{px(0.)};
                let timeline=if reviewing || focused || room<px(620.) {None} else {self.prompt_timeline(window,cx)};
                let inset=if timeline.is_some(){px(36.)}else if room>=px(640.){px(16.)}else{px(4.)};
                let chat=div().min_h_0().min_w_0().flex_1().flex().relative().px(inset).justify_center()
                    .child(conversation)
                    .children(timeline.map(|rail|div().absolute().left_0().top_0().bottom_0().flex().flex_col().justify_center().child(rail)));
                let mut row = div().flex().relative().min_h_0().flex_1().child(chat);
                if compact && self.summary_visible() {
                    if !docked_summary {
                        row=row.child(div().id("summary.backdrop").absolute().inset_0().occlude()
                            .bg(rgba(0x0000003d)).on_click(cx.listener(|v,_,_,cx|{
                                v.summary=None;cx.notify();
                            })));
                    }
                    let panel=self.summary_panel(workspace_width,cx);
                    let motion=cx.theme().motion.duration_normal;
                    row=if motion.is_zero(){row.child(panel)}else{
                        row.child(panel.with_animation("summary.enter",Animation::new(motion)
                            .with_easing(|t|1.-(1.-t).powi(3)),|el,t|el.right(px(-12.*(1.-t))).opacity(t)))
                    };
                }
                content = content.child(row);
            }
        }
        let content = if settings_page {
            let padding = if width < px(800.) || window.viewport_size().height < px(620.) {px(4.)} else {px(28.)};
            div().size_full().flex().items_center().justify_center().p(padding)
                .bg(cx.theme().muted.opacity(0.44))
                .child(interaction_motion::settings(div().size_full().max_w(px(1120.)).max_h(px(820.)).flex()
                    .rounded(px(18.)).overflow_hidden().border_1().border_color(cx.theme().border)
                    .shadow_lg().bg(cx.theme().background).child(content),cx))
        } else {content};
        let root = div()
            .size_full()
            .flex()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .text_size(cx.theme().font_size)
            .children(show_sidebar.then_some(sidebar))
            .child(content.opacity(self.motion.opacity));
        frame.root(root)
    }
}

mod saved_commands {include!("ordinary_saved_command_results.rs");}
mod tool_activity {include!("ordinary_startup_tool_activity.rs");}

mod saved_run_report {include!("ordinary_startup_saved_run_report.rs");}

#[cfg(all(test,feature="standalone",debug_assertions))]
#[path="ordinary_run_report_private_test.rs"] pub(crate) mod run_report_window;

#[cfg(all(test,feature="standalone",debug_assertions))]
#[path="ordinary_workspace_visuals.rs"] pub(crate) mod workspace_visuals;

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_loading_delayed_callbacks_cannot_release_a_newer_request() {
    use std::sync::{mpsc, Mutex};
    let state = Arc::new(Mutex::new(GitLoad::default()));
    let first = state.lock().unwrap().begin();
    let (release, wait) = mpsc::channel();
    let (done, completion) = mpsc::channel();
    let old_state = state.clone();
    let old = std::thread::spawn(move || {
        wait.recv().unwrap();
        let accepted = old_state.lock().unwrap().finish(&first);
        done.send(accepted).unwrap();
    });
    let second = state.lock().unwrap().begin();
    release.send(()).unwrap();
    assert!(!completion.recv().unwrap());
    old.join().unwrap();
    assert!(state.lock().unwrap().active());

    // Cancellation drops the request owner without completing it.
    drop(second);
    assert!(!state.lock().unwrap().active());
    let third = state.lock().unwrap().begin();
    assert!(state.lock().unwrap().finish(&third));
    assert!(!state.lock().unwrap().active());
}
