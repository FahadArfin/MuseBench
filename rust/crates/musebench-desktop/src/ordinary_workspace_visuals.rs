//! Native-only review images. Called after verifying the isolated desktop.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[path = "ordinary_diff_private_test.rs"]
pub(super) mod diff_proof;

const REQUEST: &str = "Outline a small release plan and identify the first task.";
const SIDE: &str = "Check the welcome screen.\nList any keyboard navigation issues.";
const PROJECT: &str = "Visual workspace";

#[derive(Clone, Copy, Debug)]
enum Stage {
    Studio,
    Muse,
    MuseDraft,
    Home,
    DraftHome,
    ProjectForm,
    ProjectHub,
    EmptyProject,
    HubDraft,
    MainReview,
    MainMerged,
    MainRestored,
    SideReview,
    SideCreated,
    PinnedSide,
    CodeDirectory,
    Imports,
    Commands,
    Category(&'static str),
    Customize(&'static str),
    EmptyChat,
    Created,
    NarrowHome,
    Account,
    Search,
    Work,
    Spaces,
    Sites,
    Finance,
    SearchResults,
    SeededChat,
    ReviewSummary,
    Profile,
    Settings,
}

fn ready(v: &OrdinaryStartupView, w: &Window, cx: &App, stage: Stage) -> bool {
    if !w.is_visible() || v.busy() {
        return false;
    }
    let draft = v.navigation.request.read(cx).value();
    match stage {
        Stage::Muse | Stage::MuseDraft => {
            let browser = v.personal_browser.control_status();
            v.section == Section::Personal && browser["visible"] == false
                && browser["authenticating"] == false && browser["loading"] == false
                && (if matches!(stage, Stage::MuseDraft) { draft.as_ref() == REQUEST } else { draft.is_empty() })
        }
        Stage::DraftHome => v.section == Section::Code && v.selected.is_none()
            && !v.navigation.reviewing_navigation() && draft.as_ref() == REQUEST,
        Stage::Studio=>v.studio.open,
        Stage::Home => v.section == Section::Code && v.selected.is_none()
            && !v.navigation.reviewing_navigation() && draft.is_empty(),
        Stage::ProjectForm => v.section == Section::Code && v.selected.is_none()
            && v.navigation.reviewing_navigation() && draft.as_ref() == REQUEST,
        Stage::MainReview => v.private_workspace_visible(cx) && v.pending_project_request(cx) == Some(REQUEST)
            && v.composer.fixture_draft_matches("Review the onboarding flow",cx),
        Stage::PinnedSide => v.section == Section::Overview && v.overview.ready()
            && v.overview.fixture_side_row().is_some_and(|row|row.pinned),
        Stage::SideReview => v.private_workspace_visible(cx) && v.section == Section::Code && v.navigation.linked.from_hub(),
        Stage::SideCreated => v.section == Section::Code && !v.navigation.linked.is_open()
            && v.composer.fixture_draft_matches(SIDE,cx)
            && !v.hub_request_matches(&v.overview.project,SIDE,cx),
        Stage::MainRestored => v.overview.handoff.is_none()
            && v.composer.fixture_draft_matches("Review the onboarding flow",cx),
        Stage::MainMerged => v.overview.handoff.is_none()
            && v.composer.fixture_merged_request(&format!("Review the onboarding flow\n\n{REQUEST}"),cx),
        Stage::ProjectHub => v.section == Section::Overview && v.overview.ready()
            && v.selected.as_ref().is_some_and(|s| s.project_id == v.overview.project),
        Stage::CodeDirectory => v.section == Section::Home,
        Stage::Imports => v.section == Section::Imports,
        Stage::Commands => v.palette.is_some(),
        Stage::Category(id) => v.selected_settings_category() == Some(id),
        Stage::Customize(id) => v.selected_customize_tab() == Some(id),
        Stage::EmptyProject => v.section==Section::Overview && v.overview.ready()
            && v.selected.as_ref().is_some_and(|s|s.task_id.is_none() && s.project_id==v.overview.project),
        Stage::HubDraft => v.section==Section::Code && v.composer.fixture_draft_matches(REQUEST,cx)
            && draft.as_ref()==SIDE && !v.hub_request_matches(&v.overview.project,REQUEST,cx),
        Stage::EmptyChat => v.section == Section::Code
            && v.selected.as_ref().is_some_and(|s| s.task_id.is_some())
            && !v.navigation.reviewing_navigation() && v.composer.fixture_draft_matches("",cx),
        Stage::Created => v.section == Section::Code
            && v.selected.as_ref().is_some_and(|s| s.task_id.is_some())
            && !v.navigation.reviewing_navigation() && draft.is_empty(),
        Stage::SearchResults => v.section == Section::Code && v.chat_library.has_results(),
        Stage::Search => v.section == Section::Code && v.chat_library.is_open(),
        Stage::Account => v.section == Section::Code && v.account_open,
        Stage::NarrowHome => v.section == Section::Code && v.welcome_open
            && !v.navigation.reviewing_navigation() && draft.is_empty()
            && w.viewport_size().width <= px(820.),
        Stage::Work => v.section == Section::Work && !v.work.is_busy()
            && w.viewport_size().width >= px(1000.),
        Stage::Spaces => v.section == Section::Spaces
            && v.spaces.as_ref().is_some_and(|s| !s.ui.busy())
            && w.viewport_size().width >= px(1000.),
        Stage::Sites => v.section == Section::Sites
            && v.sites.as_ref().is_some_and(|s| !s.ui.busy())
            && w.viewport_size().width >= px(1000.),
        Stage::Finance => v.section == Section::Finance && !v.finance.is_busy()
            && w.viewport_size().width >= px(1000.),
        Stage::ReviewSummary => v.fixture_summary_ready(),
        Stage::SeededChat => v.section == Section::Code
            && v.selected.as_ref().is_some_and(|s| s.task_id.is_some())
            && !v.navigation.reviewing_navigation(),
        Stage::Profile => v.section == Section::Profile,
        Stage::Settings => v.section == Section::Appearance,
    }
}

// Wait for the actual UI state to settle, with a deadline for every stage.
async fn wait_when(
    this: &WeakEntity<OrdinaryStartupView>,
    cx: &mut AsyncWindowContext,
    stage: Stage,
) -> isize {
    let timeout = match stage {
        Stage::Work | Stage::Spaces | Stage::Sites | Stage::Finance => 60,
        _ => 30,
    };
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut stable_since = None;
    let hwnd = loop {
        let handle = this.update_in(cx, |v, w, cx| {
            if !ready(v, w, cx, stage) { return None; }
            let RawWindowHandle::Win32(handle) = w.window_handle().unwrap().as_raw()
                else { panic!("expected Win32") };
            Some(handle.hwnd.get())
        }).unwrap();
        if let Some(handle) = handle {
            let since = *stable_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_millis(750) { break handle; }
        } else {
            stable_since = None;
        }
        assert!(Instant::now() < deadline, "visual stage timed out: {stage:?}");
        cx.background_executor().timer(Duration::from_millis(50)).await;
    };
    hwnd
}

async fn capture_when(
    this: &WeakEntity<OrdinaryStartupView>,
    cx: &mut AsyncWindowContext,
    name: &'static str,
    stage: Stage,
) {
    let hwnd = wait_when(this, cx, stage).await;
    cx.background_executor().spawn(async move {
        let bytes = crate::capture_windows::capture_client_jpeg(hwnd).unwrap();
        std::fs::write(name, bytes).unwrap();
    }).await;
}

pub(crate) fn run_connected_hub() {
    use local_cli::private_window::{run_window,write_new};
    use musebench_platform::{ordinary_profile::OrdinarySavedNavigation as Nav,process::with_fixture_project_msp};
    let run=std::env::current_dir().unwrap();
    assert_eq!(run.file_name().unwrap(),"run");
    let path=run.parent().unwrap().join("disposable-profile");
    assert!(!path.exists());
    let intent=crate::ordinary_launch_intent(&[
        "--ordinary-code".into(),"--new-native-data-dir".into(),path.to_string_lossy().into_owned(),
    ]).unwrap();
    let profile=Arc::new(OrdinaryProfile::create(intent.profile_request(),intent.scope()).unwrap());
    let prepare=|mode| WorkspaceStart::prepare(mode,profile.clone(),
        crate::ordinary_payload::OrdinaryPayload::WindowFixture,intent.owner_generation().to_owned()).unwrap();
    drop(prepare(OrdinaryProfileMode::New));
    let until=||Instant::now()+Duration::from_secs(10);
    let project=Nav::create_project(profile.clone(),None,None,"Connected studio","","",until()).unwrap();
    let task=Nav::create_disconnected_muse(profile.clone(),&project,None,"Review the onboarding flow",until()).unwrap();
    with_fixture_project_msp(profile.clone(),&project,&task,|peer,session|{
        let WorkspaceStart::Saved(saved)=prepare(OrdinaryProfileMode::Existing);
        let original=saved.sidebar.active.clone().unwrap();
        let mut step=0;
        let deadline=Instant::now()+Duration::from_secs(40);
        run_window(saved,run.clone(),
            move|v,w,cx|v.attach_private_window_peer(peer,session,w,cx),
            move|v,w,cx|{
                if Instant::now()>deadline {return Err(format!("Timed out at connected hub step {step} · {}",v.status));}
                if v.chat_selection_busy() {return Ok(false);}
                match step {
                    0 if v.local_cli.connected_muse() => {
                        let id=original.project_id.clone();
                        v.navigate_saved(navigation::Action::Project(id),w,cx);
                    }
                    1 if v.section==Section::Overview && v.overview.ready() => {
                        v.overview.tab=overview::HubTab::Agents;
                        v.fixture_project_roster(&original,true,cx);
                    }
                    2 if v.fixture_project_roster(&original,false,cx).as_deref()
                        == Some(&["resultReady".to_owned(),"running".to_owned()][..]) => {
                        v.overview.tab=overview::HubTab::Chats;
                        v.fixture_side_request(SIDE,w,cx);
                    }
                    3 if v.navigation.linked.from_hub() => v.fixture_confirm_side(w,cx),
                    4 if v.selected.as_ref()!=Some(&original) && v.composer.fixture_draft_matches(SIDE,cx) => {
                        if v.navigation_owners().len()!=1 || v.local_cli.connected_muse() {
                            return Err("Side chat inherited or lost the parent connection".into());
                        }
                        if !v.open_project_overview(original.project_id.clone(),w,cx) {return Ok(false);}
                    }
                    5 if v.section==Section::Overview && v.overview.ready() => {
                        v.overview.tab=overview::HubTab::Agents;
                        v.fixture_project_roster(&original,true,cx);
                    }
                    6 if v.fixture_project_roster(&original,false,cx).as_deref()==Some(&["closed".to_owned()][..]) => {
                        v.overview.tab=overview::HubTab::Chats;
                        let row=v.overview.fixture_lead_row();
                        v.open_hub_chat(&row,w,cx);
                    }
                    7 if v.selected.as_ref()==Some(&original) && v.local_cli.connected_muse() => {
                        write_new(&run.join("observed.json"),&serde_json::json!({
                            "initial":["resultReady","running"],"parked":["closed"],
                            "isolatedSideDraft":true,"restoredParent":true
                        }));
                        return Ok(true);
                    }
                    _=>return Ok(false),
                }
                step+=1;
                cx.notify();
                Ok(false)
            });
    });
}

pub(crate) fn run() {
    render_workspace(false)
}

pub(crate) fn run_voice() {
    render_workspace(true)
}

fn render_workspace(live_voice: bool) {
    let cwd = std::env::current_dir().unwrap();
    let path = cwd.join("visual-profile");
    assert!(!path.exists());
    let intent = crate::ordinary_launch_intent(&[
        "--ordinary-code".into(),
        "--new-native-data-dir".into(),
        path.to_string_lossy().into_owned(),
    ])
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    let inputs = crate::ordinary_payload::OrdinaryPayload::WindowFixture;
    let prepare = |mode| {
        WorkspaceStart::prepare(
            mode,
            profile.clone(),
            inputs.clone(),
            intent.owner_generation().to_owned(),
        )
        .unwrap()
    };
    let WorkspaceStart::Saved(mut saved) = prepare(intent.profile_request().mode());
    let seeded = live_voice || std::env::var_os("MUSEBENCH_VISUAL_CHAT").is_some();
    let diff = !live_voice && std::env::var_os("MUSEBENCH_VISUAL_DIFF").is_some();
    if diff {
        drop(saved);
        diff_proof::seed(&profile, &path);
        let WorkspaceStart::Saved(reopened) = prepare(OrdinaryProfileMode::Existing);
        saved = reopened;
    } else if seeded {
        use musebench_platform::ordinary_profile::{
            OrdinarySavedComposer, OrdinarySavedNavigation as Nav,
        };
        drop(saved);
        let until = || Instant::now() + Duration::from_secs(10);
        let project =
            Nav::create_project(profile.clone(), None, None, "Studio", "", "", until()).unwrap();
        // Populate the hub from real saved chats, never a connected session.
        let mut prior = None;
        for request in [
            "Review the onboarding flow",
            "Check keyboard shortcuts",
            "Draft the release notes",
            "Plan the launch",
        ] {
            prior = Some(Nav::create_with_defaults(
                profile.clone(), &project, prior.as_deref(), request, true, &Default::default(), until(),
            ).unwrap());
        }
        let task = prior.unwrap();
        OrdinarySavedComposer::open(profile.clone(), &project, &task, until())
            .unwrap()
            .save_text(
                "Outline the release notes for our next update.",
                "chat",
                until(),
            )
            .unwrap();
        let WorkspaceStart::Saved(reopened) = prepare(OrdinaryProfileMode::Existing);
        saved = reopened;
    }
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(850.)),
                    cx,
                ))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |w, cx| {
                cx.new(|cx| {
                    let mut view = OrdinaryStartupView::new(saved, w, cx);
                    // Never open a provider browser in a private window.
                    view.personal_browser.default_chat_pending = false;
                    cx.spawn_in(w, async move |this, cx| {
                        if !live_voice && std::env::var_os("MUSEBENCH_VISUAL_EXTENSIONS").is_some() {
                            wait_when(&this, cx, Stage::Muse).await;
                            this.update_in(cx, |v,w,cx| assert!(v.settings_overview(w,cx))).unwrap();
                            wait_when(&this,cx,Stage::Settings).await;
                            this.update_in(cx, |v,w,cx| assert!(v.select_settings_category("plugins",w,cx))).unwrap();
                            capture_when(&this,cx,"settings.jpg",Stage::Category("plugins")).await;
                            for (id, name) in [
                                ("plugins","plugins.jpg"), ("skills","skills.jpg"), ("connectors","connectors.jpg"),
                                ("hooks","hooks.jpg"), ("mcp","mcp.jpg"),
                            ] {
                                this.update_in(cx, |v,w,cx| assert!(v.select_customize_tab(id,w,cx))).unwrap();
                                capture_when(&this,cx,name,Stage::Customize(id)).await;
                                if id == "hooks" {
                                    this.update_in(cx, |v,_,cx| v.fixture_catalog_item("hook:git-changes",cx)).unwrap();
                                    capture_when(&this,cx,"template.jpg",Stage::Customize(id)).await;
                                }
                            }
                            this.update_in(cx, |v,_,cx| v.fixture_catalog_item("mcp:linear",cx)).unwrap();
                            capture_when(&this,cx,"setup.jpg",Stage::Customize("mcp")).await;
                            for (tab, name) in [("plugins","install.jpg"), ("skills","import.jpg")] {
                                this.update_in(cx, |v,w,cx| {
                                    assert!(v.select_customize_tab(tab,w,cx));
                                    v.show_catalog_manager(tab,cx);
                                }).unwrap();
                                capture_when(&this,cx,name,Stage::Customize(tab)).await;
                            }
                            this.update_in(cx, |v,w,cx| {
                                w.resize(size(px(800.),px(760.)));
                                assert!(v.select_customize_tab("plugins",w,cx));
                            }).unwrap();
                            capture_when(&this,cx,"compact.jpg",Stage::Customize("plugins")).await;
                            this.update_in(cx, |v,_,cx| v.fixture_catalog_item("plugin:anthropics:code-review",cx)).unwrap();
                            capture_when(&this,cx,"guide.jpg",Stage::Customize("plugins")).await;
                            this.update_in(cx, |_,w,_| w.remove_window()).unwrap();
                            return;
                        }
                        if !live_voice && std::env::var_os("MUSEBENCH_VISUAL_SETTINGS").is_some() {
                            wait_when(&this, cx, Stage::Muse).await;
                            this.update_in(cx, |v, w, cx| assert!(v.settings_overview(w, cx))).unwrap();
                            capture_when(&this, cx, "overview.jpg", Stage::Settings).await;
                            for (id, name) in [
                                ("general", "general.jpg"), ("notifications", "notifications.jpg"),
                                ("account", "account.jpg"), ("code", "code.jpg"),
                                ("voice", "voice.jpg"), ("connections", "connections.jpg"),
                                ("shortcuts", "shortcuts.jpg"), ("desktop", "desktop.jpg"),
                                ("mobile", "mobile.jpg"), ("memory", "memory.jpg"),
                                ("billing", "billing.jpg"),
                            ] {
                                this.update_in(cx, |v, w, cx| assert!(v.select_settings_category(id, w, cx))).unwrap();
                                capture_when(&this, cx, name, Stage::Category(id)).await;
                            }
                            this.update_in(cx, |_, w, cx| {
                                w.resize(size(px(800.), px(760.)));
                                let prefs = serde_json::Map::from_iter([("theme".into(), serde_json::json!("light"))]);
                                crate::settings_destination::apply_appearance_preferences(&prefs, w, cx);
                                cx.notify();
                            }).unwrap();
                            capture_when(&this, cx, "compact.jpg", Stage::Category("billing")).await;
                            this.update_in(cx, |v, w, cx| {
                                v.appearance.apply(w,cx);
                                w.resize(size(px(1200.), px(850.)));
                            }).unwrap();
                            for (plans, name) in [(true, "plans.jpg"), (false, "analytics.jpg")] {
                                this.update_in(cx, |v, w, cx| v.fixture_usage_tab(plans, w, cx)).unwrap();
                                capture_when(&this, cx, name, Stage::Category("billing")).await;
                            }
                            this.update_in(cx, |_, w, _| w.remove_window()).unwrap();
                            return;
                        }
                        if live_voice {
                            wait_when(&this, cx, Stage::SeededChat).await;
                            OrdinaryStartupView::exercise_voice_composer(&this, cx).await;
                            this.update_in(cx, |_, w, _| w.remove_window()).unwrap();
                            return;
                        }
                        if seeded && std::env::var_os("MUSEBENCH_VISUAL_WAVEFORM").is_some() {
                            wait_when(&this, cx, Stage::SeededChat).await;
                            this.update_in(cx, |v,w,cx| v.fixture_voice_setup(0,w,cx)).unwrap();
                            capture_when(&this,cx,"idle.jpg",Stage::SeededChat).await;
                            for (pressed, name) in [(false,"hover.jpg"), (true,"pressed.jpg")] {
                                this.update_in(cx, |_,w,cx| OrdinaryStartupView::preview_waveform_pointer(pressed,w,cx)).unwrap();
                                capture_when(&this,cx,name,Stage::SeededChat).await;
                            }
                            // Close before mouse-up so this visual check cannot start a call.
                            this.update_in(cx, |_,w,_| w.remove_window()).unwrap();
                            return;
                        }
                        if diff {
                            diff_proof::exercise(&this, cx).await;
                            this.update_in(cx, |_, w, _| w.remove_window()).unwrap();
                            return;
                        }
                        if seeded {
                            capture_when(&this, cx, "chat.jpg", Stage::SeededChat).await;
                            if std::env::var_os("MUSEBENCH_VISUAL_SEARCH").is_some() {
                                this.update_in(cx, |v, w, cx| {
                                    v.search_project_chats(w, cx);
                                    v.search_project_chats(w, cx);
                                }).unwrap();
                                capture_when(&this, cx, "results.jpg", Stage::SearchResults).await;
                                this.update_in(cx, |v, _, cx| { v.chat_library.dismiss(); cx.notify(); }).unwrap();
                            }
                            if std::env::var_os("MUSEBENCH_VISUAL_VOICE").is_some(){
                                for (stage,name) in ["composer-empty.jpg","dictate-setup.jpg","call-setup.jpg","access.jpg","reasoning.jpg"].into_iter().enumerate(){
                                    this.update_in(cx,|v,w,cx|v.fixture_voice_setup(stage,w,cx)).unwrap();
                                    capture_when(&this,cx,name,Stage::SeededChat).await;
                                }
                                this.update_in(cx,|v,w,cx|v.fixture_voice_setup(5,w,cx)).unwrap();
                            }
                            // In-memory design samples only. Never persist example tool results.
                            this.update_in(cx,|v,_,cx|{
                                assert_eq!(v.messages.len(),2);
                                for (role,text) in [
                                    ("user","Can you check the welcome screen before we ship?"),
                                    ("assistant","The layout works at desktop width. The project name wraps on smaller screens, so I’d shorten the heading and keep the primary action visible."),
                                ] {
                                    v.messages.push(serde_json::from_value(serde_json::json!({
                                        "id":role,"role":role,"revision":"sample","offset":0,
                                        "text":text,"textLength":text.encode_utf16().count()
                                    })).unwrap());
                                }
                                v.history_viewport.apply(&v.messages,None,true,true);
                                cx.notify();
                            }).unwrap();
                            capture_when(&this,cx,"sample-conversation.jpg",Stage::SeededChat).await;
                            this.update_in(cx,|v,_,cx|{v.fixture_activity();v.remeasure_activity();cx.notify();}).unwrap();
                            capture_when(&this,cx,"sample-activity.jpg",Stage::SeededChat).await;
                            if std::env::var_os("MUSEBENCH_VISUAL_VOICE").is_some(){
                                this.update_in(cx,|v,w,cx|{
                                    assert!(v.workspace_shortcut(&Keystroke::parse("ctrl-.").unwrap(),w,cx));
                                    assert!(v.summary_visible());
                                }).unwrap();
                                capture_when(&this,cx,"summary.jpg",Stage::SeededChat).await;
                                this.update_in(cx,|v,w,cx|{
                                    assert!(v.workspace_shortcut(&Keystroke::parse("ctrl-shift-s").unwrap(),w,cx));
                                    assert!(!v.summary_visible());
                                }).unwrap();
                            }
                            this.update_in(cx,|v,_,cx|{
                                v.tool_activity=Default::default();
                                for turn in 1..32 {
                                    let (prompt,answer)=match turn {
                                        17=>("What did we finish today?", "Updated the welcome screen, improved keyboard navigation, and added a smaller layout for laptops. The release checklist is ready for review."),
                                        18=>("Which items still need review?", "The export flow and project picker need a final look. Both are on the checklist."),
                                        19=>("Can you summarize the changes for the team?", "The new project flow now starts with a name and an optional folder. Recent chats are easier to reach."),
                                        20=>("How does it work with the keyboard?", "Use the arrow keys to browse the timeline. Enter opens the prompt and Shift+Enter opens its reply."),
                                        _=>("Review the next item in the launch checklist.", "The layout adapts to the available space and keeps the most important actions visible."),
                                    };
                                    for (role,text) in [("user",prompt),("assistant",answer)] {
                                        v.messages.push(serde_json::from_value(serde_json::json!({
                                            "id":format!("{role}-{turn}"),"role":role,"revision":"sample",
                                            "offset":0,"text":text,"textLength":text.encode_utf16().count()
                                        })).unwrap());
                                    }
                                }
                                v.history_viewport.apply(&v.messages,None,true,true);
                                cx.notify();
                            }).unwrap();
                            wait_when(&this,cx,Stage::SeededChat).await;
                            this.update_in(cx,|v,w,cx|v.fixture_timeline(17,true,w,cx)).unwrap();
                            capture_when(&this,cx,"timeline.jpg",Stage::SeededChat).await;
                            this.update_in(cx,|v,w,cx|v.fixture_timeline(17,false,w,cx)).unwrap();
                            capture_when(&this,cx,"timeline-preview.jpg",Stage::SeededChat).await;
                            this.update_in(cx,|v,_,_|v.prompt_rail.reset()).unwrap();
                            this.update_in(cx,|v,_,cx|{
                                v.messages.truncate(2);
                                v.history_viewport.apply(&v.messages,None,true,true);
                                v.tool_activity=Default::default();
                                cx.notify();
                            }).unwrap();
                            this.update_in(cx, |v, w, cx| {
                                let id = v.selected.as_ref().unwrap().project_id.clone();
                                v.navigate_saved(navigation::Action::Project(id), w, cx);
                            }).unwrap();
                            capture_when(&this, cx, "project-hub.jpg", Stage::ProjectHub).await;
                            for (tab, name) in [
                                (overview::HubTab::Agents, "project-agents.jpg"),
                                (overview::HubTab::Files, "project-files.jpg"),
                            ] {
                                this.update_in(cx, |v, _, cx| {
                                    v.overview.tab = tab;
                                    cx.notify();
                                }).unwrap();
                                capture_when(&this, cx, name, Stage::ProjectHub).await;
                            }
                            this.update_in(cx, |v,w,cx| {
                                v.overview.tab = overview::HubTab::Chats;
                                v.fixture_main_request(REQUEST,w,cx);
                            }).unwrap();
                            capture_when(&this, cx, "main-review.jpg", Stage::MainReview).await;
                            this.update_in(cx, |v,w,cx| {
                                v.merge_project_request("stale",w,cx);
                                assert!(v.composer.fixture_draft_matches("Review the onboarding flow",cx));
                                v.merge_project_request("Review the onboarding flow",w,cx);
                            }).unwrap();
                            capture_when(&this, cx, "main-merged.jpg", Stage::MainMerged).await;
                            this.update_in(cx, |v,w,cx| v.discard_and_reload_composer(w,cx)).unwrap();
                            wait_when(&this, cx, Stage::MainRestored).await;
                            this.update_in(cx, |v,w,cx| {
                                assert!(v.open_project_overview(v.overview.project.clone(),w,cx));
                            }).unwrap();
                            wait_when(&this, cx, Stage::ProjectHub).await;
                            this.update_in(cx, |v,w,cx| v.fixture_side_request(SIDE,w,cx)).unwrap();
                            capture_when(&this, cx, "side-review.jpg", Stage::SideReview).await;
                            this.update_in(cx, |v,w,cx| v.fixture_confirm_side(w,cx)).unwrap();
                            capture_when(&this, cx, "side-created.jpg", Stage::SideCreated).await;
                            this.update_in(cx, |v,w,cx| {
                                assert!(v.open_project_overview(v.overview.project.clone(),w,cx));
                            }).unwrap();
                            wait_when(&this,cx,Stage::ProjectHub).await;
                            this.update_in(cx, |v,w,cx| {
                                let row=v.overview.fixture_side_row().unwrap();
                                assert!(!row.pinned);
                                v.toggle_hub_pin(row,w,cx);
                            }).unwrap();
                            capture_when(&this,cx,"pinned-side.jpg",Stage::PinnedSide).await;
                            this.update_in(cx, |v,w,cx| {
                                let mut row=v.overview.fixture_side_row().unwrap();
                                row.updated_at.push('!');
                                v.open_hub_chat(&row,w,cx);
                                assert!(!v.loading);
                                let lead=v.overview.fixture_lead_row();
                                v.open_hub_chat(&lead,w,cx);
                            }).unwrap();
                            wait_when(&this,cx,Stage::MainRestored).await;
                            this.update_in(cx, |v,w,cx| {
                                assert!(v.open_project_overview(v.overview.project.clone(),w,cx));
                            }).unwrap();
                            wait_when(&this,cx,Stage::PinnedSide).await;
                            this.update_in(cx, |v,w,cx| {
                                let current=v.overview.fixture_side_row().unwrap();
                                v.open_hub_chat(&current,w,cx);
                            }).unwrap();
                            wait_when(&this,cx,Stage::SideCreated).await;
                            let original=this.update_in(cx, |v,w,cx| {
                                let id=v.selected.as_ref().unwrap().project_id.clone();
                                v.navigate_saved(navigation::Action::CreateProject(
                                    "Second studio".into(),String::new(),String::new()),w,cx);
                                id
                            }).unwrap();
                            wait_when(&this,cx,Stage::EmptyProject).await;
                            this.update_in(cx, |v,w,cx| {
                                v.navigation.request.update(cx,|field,cx|field.set_value(SIDE,w,cx));
                                v.fixture_first_request(REQUEST,w,cx);
                            }).unwrap();
                            wait_when(&this,cx,Stage::HubDraft).await;
                            this.update_in(cx, |v,w,cx|v.new_project_chat(&original,w,cx)).unwrap();
                            wait_when(&this,cx,Stage::EmptyChat).await;
                            this.update_in(cx, |v,_,cx| {
                                assert_eq!(v.selected.as_ref().unwrap().project_id,original);
                                assert_eq!(v.navigation.request.read(cx).value().as_ref(),SIDE);
                            }).unwrap();
                        } else {
                            // Observe actual rendered progress, without forcing the OS
                            // motion preference or waiting on an exact frame rate.
                            for _ in 0..45 {
                                cx.background_executor().timer(Duration::from_millis(16)).await;
                                let (phase,handle) = this.update_in(cx, |v,w,_| {
                                    let RawWindowHandle::Win32(handle) = w.window_handle().unwrap().as_raw()
                                        else { panic!("expected Win32") };
                                    (v.motion.intro, handle.hwnd.get())
                                }).unwrap();
                                if (0.35..0.94).contains(&phase) {
                                    cx.background_executor().spawn(async move {
                                        let image=crate::capture_windows::capture_client_jpeg(handle).unwrap();
                                        std::fs::write("intro.jpg",image).unwrap();
                                    }).await;
                                    break;
                                }
                                if phase>=1. {break;}
                            }
                            capture_when(&this, cx, "muse.jpg", Stage::Muse).await;
                            this.update_in(cx, |v, w, cx| {
                                v.personal_browser.fixture_home_text("Plan a weekend photography trip.", w, cx);
                                assert!(v.personal_browser.home_draft_private(cx));
                                cx.notify();
                            }).unwrap();
                            capture_when(&this, cx, "muse-prompt.jpg", Stage::Muse).await;
                            this.update_in(cx, |v, w, cx| {
                                assert!(v.cycle_home_draft(false, w, cx));
                                assert!(!v.personal_browser.home_draft_private(cx));
                                assert!(v.cycle_home_draft(true, w, cx));
                                assert!(v.personal_browser.home_draft_private(cx));
                                v.personal_browser.fixture_home_text("", w, cx);
                                assert!(!v.personal_browser.home_draft_private(cx));
                                cx.notify();
                            }).unwrap();
                            this.update_in(cx, |v, w, cx| {
                                assert!(v.section == Section::Personal);
                                assert_eq!(v.motion.intro,1.);
                                assert_eq!(v.motion.position,0.);
                                v.switch_product(false, w, cx);
                                assert!(v.section == Section::Code);
                            }).unwrap();
                            if std::env::var_os("MUSEBENCH_VISUAL_ROOM").is_some(){
                                for (office,name) in [(true,"office.jpg"),(false,"list.jpg")]{
                                    this.update_in(cx,|v,_,cx|{v.sample_office=Some(office);cx.notify();}).unwrap();
                                    capture_when(&this,cx,name,Stage::Home).await;
                                }
                                for (mode,name) in ["images.jpg","video.jpg","objects.jpg"].into_iter().enumerate(){
                                    this.update_in(cx,|v,_,cx|{v.sample_office=None;v.personal_product=true;v.section=Section::Work;v.studio.open=true;v.studio.mode=mode;cx.notify();}).unwrap();
                                    capture_when(&this,cx,name,Stage::Studio).await;
                                }
                                this.update_in(cx,|v,_,cx|{v.studio.mode=0;v.studio.object=Some(0);cx.notify();}).unwrap();
                                capture_when(&this,cx,"placement.jpg",Stage::Studio).await;
                                this.update_in(cx,|_,w,_|w.remove_window()).unwrap();
                                return;
                            }
                            capture_when(&this, cx, "home.jpg", Stage::Home).await;
                            this.update_in(cx, |v, w, cx| {
                                assert_eq!(v.motion.position,1.);
                                assert!(v.navigation.request.read(cx).value().is_empty());
                                v.navigation.request.update(cx, |field, cx| field.set_value(REQUEST, w, cx));
                                v.navigation.request.read(cx).focus_handle(cx).focus(w, cx);
                                cx.notify();
                            }).unwrap();
                            capture_when(&this, cx, "draft-home.jpg", Stage::DraftHome).await;
                            this.update_in(cx, |v, w, cx| {
                                v.welcome_open = false;
                                v.navigation.show_new_project(w, cx);
                                cx.notify();
                            }).unwrap();
                            capture_when(&this, cx, "project-form.jpg", Stage::ProjectForm).await;
                            this.update_in(cx, |v, w, cx| {
                                // Close the form before switching products. The unsent
                                // request belongs to Code and must survive both switches.
                                assert!(v.navigation.close_focused_form(w, cx));
                                assert!(!v.navigation.reviewing_navigation());
                                assert_eq!(v.navigation.request.read(cx).value().as_ref(), REQUEST);
                                cx.notify();
                                v.switch_product(true, w, cx);
                                assert!(v.section == Section::Personal);
                                assert_eq!(v.navigation.request.read(cx).value().as_ref(), REQUEST);
                            }).unwrap();
                            wait_when(&this, cx, Stage::MuseDraft).await;
                            this.update_in(cx, |v, w, cx| {
                                v.switch_product(false, w, cx);
                                assert!(v.section == Section::Code);
                                assert_eq!(v.navigation.request.read(cx).value().as_ref(), REQUEST);
                                assert!(!v.navigation.reviewing_navigation());
                            }).unwrap();
                            wait_when(&this, cx, Stage::DraftHome).await;
                            this.update_in(cx, |v, w, cx| {
                                v.navigation.show_new_project(w, cx);
                                cx.notify();
                                assert_eq!(v.navigation.request.read(cx).value().as_ref(), REQUEST);
                                v.navigate_saved(navigation::Action::CreateProject(
                                    PROJECT.into(), String::new(), String::new()), w, cx);
                            }).unwrap();
                            // A project opens its empty hub. Creating it must neither send
                            // the Home draft nor silently create the first conversation.
                            capture_when(&this, cx, "empty-project.jpg", Stage::EmptyProject).await;
                            this.update_in(cx, |v, w, cx| {
                                assert_eq!(v.navigation.request.read(cx).value().as_ref(), REQUEST);
                                let project = v.selected.as_ref().unwrap().project_id.clone();
                                v.navigate_saved(navigation::Action::CreateChat(
                                    project, REQUEST.to_owned(), true), w, cx);
                            }).unwrap();
                            capture_when(&this, cx, "created.jpg", Stage::Created).await;
                            this.update_in(cx, |v, _, cx| {
                                assert!(v.navigation.request.read(cx).value().is_empty());
                                assert!(v.composer.fixture_draft_matches(REQUEST,cx));
                                v.account_open = true;
                                cx.notify();
                            }).unwrap();
                            capture_when(&this, cx, "account.jpg", Stage::Account).await;
                            this.update_in(cx, |v,w,cx|{
                                v.account_open=false;
                                let project=v.selected.as_ref().unwrap().project_id.clone();
                                v.new_project_chat(&project,w,cx);
                            }).unwrap();
                            capture_when(&this,cx,"chat-form.jpg",Stage::EmptyChat).await;
                            this.update_in(cx, |v, w, cx| {
                                v.account_open = false;
                                v.welcome_open = true;
                                w.resize(size(px(720.), px(850.)));
                                cx.notify();
                            }).unwrap();
                            capture_when(&this, cx, "narrow-home.jpg", Stage::NarrowHome).await;
                            this.update_in(cx, |_, w, cx| {
                                let prefs = serde_json::Map::from_iter([("theme".into(), serde_json::json!("light"))]);
                                crate::settings_destination::apply_appearance_preferences(&prefs,w,cx);
                                cx.notify();
                            }).unwrap();
                            capture_when(&this, cx, "light-home.jpg", Stage::NarrowHome).await;
                            this.update_in(cx, |v, w, cx| {
                                v.appearance.apply(w,cx);
                                w.resize(size(px(1200.), px(850.)));
                            }).unwrap();
                            this.update_in(cx, |v, w, cx| {
                                v.search_project_chats(w,cx);
                                v.chat_library.focus_search(w,cx);
                            }).unwrap();
                            capture_when(&this, cx, "search.jpg", Stage::Search).await;
                            this.update_in(cx, |v, _, cx| { v.chat_library.dismiss(); cx.notify(); }).unwrap();
                            this.update_in(cx, |v, w, cx| assert!(v.open_palette(w,cx))).unwrap();
                            capture_when(&this, cx, "commands.jpg", Stage::Commands).await;
                            this.update_in(cx, |v, w, cx| v.dismiss_palette(w,cx)).unwrap();
                            // Only open the local landing pages. No project content,
                            // cloud actions, provider calls or sharing controls are activated.
                            for (section, name, stage) in [
                                (Section::Home, "code-home.jpg", Stage::CodeDirectory),
                                (Section::Imports, "imports.jpg", Stage::Imports),
                                (Section::Work, "work.jpg", Stage::Work),
                                (Section::Spaces, "spaces.jpg", Stage::Spaces),
                                (Section::Sites, "sites.jpg", Stage::Sites),
                                (Section::Finance, "finance.jpg", Stage::Finance),
                            ] {
                                this.update_in(cx, |v, w, cx| {
                                    if section == Section::Work { v.switch_product(true,w,cx); }
                                    assert!(v.navigate_local_section(section, w, cx));
                                    v.welcome_open = false;
                                }).unwrap();
                                capture_when(&this, cx, name, stage).await;
                                if section == Section::Work {
                                    this.update_in(cx, |v, _, cx| {
                                        v.work.focus_library_fixture();
                                        cx.notify();
                                    }).unwrap();
                                    capture_when(&this, cx, "work-focus.jpg", stage).await;
                                } else if section == Section::Sites {
                                    this.update_in(cx, |v, w, cx| {
                                        let title = v.sites.as_ref().unwrap().ui.title.clone();
                                        title.update(cx, |field, cx| field.set_value("Studio North", w, cx));
                                        cx.notify();
                                    }).unwrap();
                                    capture_when(&this, cx, "site-title.jpg", stage).await;
                                    this.update_in(cx, |v, w, cx| {
                                        let title = v.sites.as_ref().unwrap().ui.title.clone();
                                        title.update(cx, |field, cx| field.set_value("", w, cx));
                                        cx.notify();
                                    }).unwrap();
                                } else if section == Section::Finance {
                                    this.update_in(cx, |v, w, cx| v.finance.show_sample_fixture(w, cx)).unwrap();
                                    capture_when(&this, cx, "finance-sample.jpg", stage).await;
                                }
                            }
                        }
                        this.update_in(cx, |v, w, cx| {
                            v.section = Section::Profile;
                            v.read_profile_activity(w, cx);
                        }).unwrap();
                        capture_when(&this, cx, "profile.jpg", Stage::Profile).await;
                        this.update_in(cx, |v, w, cx| assert!(v.settings_overview(w, cx))).unwrap();
                        capture_when(&this, cx, "settings.jpg", Stage::Settings).await;
                        if !seeded {
                            // Local read-only destinations only. Do not initialize a provider,
                            // launch an external browser or request any account-specific data.
                            for (id, name) in [
                                ("account", "settings-account.jpg"),
                                ("general", "settings-general.jpg"),
                                ("code", "settings-code.jpg"),
                                ("notifications", "settings-notifications.jpg"),
                                ("voice", "settings-voice.jpg"),
                                ("shortcuts", "settings-shortcuts.jpg"),
                                ("connections", "settings-connections.jpg"),
                            ] {
                                this.update_in(cx, |v, w, cx| assert!(v.select_settings_category(id, w, cx))).unwrap();
                                capture_when(&this, cx, name, Stage::Category(id)).await;
                            }
                            for (id, name) in [
                                ("plugins", "plugins.jpg"),
                                ("connectors", "connectors.jpg"),
                                ("skills", "skills.jpg"),
                                ("mcp", "mcp-servers.jpg"),
                                ("hooks", "hooks.jpg"),
                            ] {
                                this.update_in(cx, |v, w, cx| assert!(v.select_customize_tab(id, w, cx))).unwrap();
                                capture_when(&this, cx, name, Stage::Customize(id)).await;
                            }
                        }
                        this.update_in(cx, |_, w, _| w.remove_window()).unwrap();
                    })
                    .detach();
                    view
                })
            })
            .unwrap();
        });
    if live_voice {
        assert!(profile.voice_keywords().is_err());
        assert!(cwd.join("voice-verified.json").is_file());
        return;
    }
    if std::env::var_os("MUSEBENCH_VISUAL_EXTENSIONS").is_some() {
        for name in ["settings","plugins","skills","connectors","hooks","mcp","setup","compact","install","import","guide","template"] {
            assert!(cwd.join(format!("{name}.jpg")).metadata().unwrap().len() > 10000);
        }
        return;
    }
    if std::env::var_os("MUSEBENCH_VISUAL_SETTINGS").is_some() {
        for name in ["overview","general","notifications","account","code","voice","connections","shortcuts","desktop","mobile","memory","billing","plans","analytics","compact"] {
            assert!(cwd.join(format!("{name}.jpg")).metadata().unwrap().len() > 10000);
        }
        return;
    }
    if seeded && std::env::var_os("MUSEBENCH_VISUAL_WAVEFORM").is_some() {
        for name in ["idle.jpg","hover.jpg","pressed.jpg"] {
            assert!(cwd.join(name).metadata().unwrap().len()>10000);
        }
        return;
    }
    if diff {
        let uncertain = std::env::var("MUSEBENCH_VISUAL_DIFF").as_deref() == Ok("uncertain");
        assert!(cwd.join(if uncertain { "diff-after.jpg" } else { "diff-restored.jpg" }).is_file());
        return;
    }
    if !seeded && std::env::var_os("MUSEBENCH_VISUAL_ROOM").is_some() {
        for name in ["office.jpg","list.jpg","images.jpg","video.jpg","objects.jpg","placement.jpg"] {
            assert!(cwd.join(name).metadata().unwrap().len()>10000,"missing capture {name}");
        }
        return;
    }
    assert!(cwd.join(if seeded { "chat.jpg" } else { "home.jpg" }).is_file()
        && cwd.join("profile.jpg").is_file() && cwd.join("settings.jpg").is_file());
    if !seeded {
        for name in [
            "muse.jpg", "draft-home.jpg", "project-form.jpg", "chat-form.jpg", "created.jpg", "narrow-home.jpg",
            "work.jpg", "spaces.jpg", "sites.jpg", "finance.jpg",
        ] {
            assert!(cwd.join(name).is_file(), "missing {name}");
        }
    }
}
