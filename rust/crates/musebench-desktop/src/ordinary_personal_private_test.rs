use super::*;
use serde::Deserialize;
use std::sync::Mutex;

mod sharing { include!("ordinary_spaces_private_window_test.rs"); }

// This ignored test is launched twice by the private desktop operator. Release
// builds have neither this entry point nor a way to replace official routes.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    port: u16,
    #[serde(default)]
    viewport_only: bool,
    #[serde(default)]
    spaces_host: bool,
    #[serde(default)]
    voice: bool,
    #[serde(default)]
    control_routes: bool,
    #[serde(default)]
    service_tools: bool,
    #[serde(default)]
    collection_tools: bool,
    #[serde(default)]
    meta_tools: bool,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetThreadDesktop(id: u32) -> isize;
    fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> isize;
    fn GetUserObjectInformationW(
        handle: isize,
        index: u32,
        buffer: *mut u16,
        len: u32,
        used: *mut u32,
    ) -> i32;
    fn CloseDesktop(handle: isize) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}
fn desktop_name(handle: isize) -> String {
    let mut name = [0u16; 256];
    let mut used = 0;
    assert_ne!(handle, 0);
    assert_ne!(
        unsafe { GetUserObjectInformationW(handle, 2, name.as_mut_ptr(), 512, &mut used) },
        0
    );
    String::from_utf16(&name[..name.iter().position(|c| *c == 0).unwrap()]).unwrap()
}
#[cfg(debug_assertions)]
#[::core::prelude::v1::test]
#[ignore = "renders disposable native Home and Profile windows on an isolated Windows desktop"]
fn private_workspace_visuals() {
    verify_private_desktop();
    crate::ordinary_startup_view::workspace_visuals::run();
}

#[cfg(debug_assertions)]
#[::core::prelude::v1::test]
#[ignore = "uses separate paid Meta API credits with synthetic WAVs on an isolated Windows desktop"]
fn private_muse_voice_composer() {
    verify_private_desktop();
    assert_eq!(std::env::var("MB_TEST_FEATURES").as_deref(), Ok("live-composer"));
    crate::ordinary_startup_view::workspace_visuals::run_voice();
}

#[cfg(debug_assertions)]
#[::core::prelude::v1::test]
#[ignore = "requires an isolated Windows desktop and the bundled inert chat peer"]
fn private_chat_enter_window() {
    verify_private_desktop();
    crate::ordinary_startup_view::local_cli::private_window::chat_enter::run();
}

#[cfg(debug_assertions)]
#[::core::prelude::v1::test]
#[ignore = "runs the project hub with an inert MSP peer on a private Windows desktop"]
fn private_connected_project_hub() {
    verify_private_desktop();
    crate::ordinary_startup_view::workspace_visuals::run_connected_hub();
}

fn verify_private_desktop() {
    let tag = std::env::var("MUSEBENCH_PROBE_DESKTOP").unwrap();
    let id = tag.strip_prefix("MuseBenchProbe").unwrap();
    assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        desktop_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) }),
        tag
    );
    let input = unsafe { OpenInputDesktop(0, 0, 1) };
    let name = desktop_name(input);
    unsafe { CloseDesktop(input) };
    assert_ne!(name, tag);
}
fn verify_tool_controllers(pane:&Pane,cx:&App)->Result<(),String>{
    use tool_navigation::Tool;
    use windows::core::BOOL;
    let mut identities=std::collections::BTreeSet::new();
    for tool in [Tool::Search,Tool::Feed,Tool::Library] {
        let kind=Kind::Tool(tool);
        let tab=pane.tab(kind).ok_or("Expected retained Muse service tab")?;
        let state=tab.state.borrow();
        let controller=tab.view.read(cx).raw().controller();
        let mut visible=BOOL::default();
        unsafe{controller.IsVisible(&mut visible)}.map_err(|_|"Could not read native service visibility")?;
        if !identities.insert(controller.as_raw() as usize) || !state.committed_site || state.closed || state.navigation==0 ||
            visible.as_bool()!=(pane.selected==Some(kind)) || state.visible!=visible.as_bool() {return Err("Service controller identity or visibility differs".into());}
    }
    if pane.selected!=Some(Kind::Tool(Tool::Search)){return Err("Selected retained search service differs".into());}
    Ok(())
}
#[derive(Clone, Copy, PartialEq)]
enum Step {
    Draft,
    Newline,
    Submit,
    Preference,
    Settings,
    ClosedSettings,
    ComposerFocus,
    PriorArea,
    Sidebar,
    Search,
    ClosedSearch,
    NewChat,
    OpenBot,
    Write,
    Hide,
    Show,
    OpenChat,
    Shared,
    Return,
    Retained,
    Reopened,
    Close,
}
struct Journey {
    step: Step,
    reading: bool,
    answer: Arc<Mutex<Option<String>>>,
    reopen: bool,
}

impl Journey {
    fn page(&mut self, pane: &Pane, kind: Kind, cx: &App, script: &str) -> Result<bool, String> {
        let Some(tab) = pane.tab(kind) else {
            return Ok(false);
        };
        // Script execution alone also succeeds inside an invisible WebView.
        if !tab.state.borrow().visible || !tab.view.read(cx).visible() {
            return Ok(false);
        }
        if tab.state.borrow().failed {
            return Err("fixture navigation failed".into());
        }
        if self.reading {
            let Some(value) = self.answer.lock().unwrap().take() else {
                return Ok(false);
            };
            self.reading = false;
            return match value.as_str() {
                "ready" => Ok(true),
                "pending" => Ok(false),
                _ => Err(format!("fixture observation: {value}")),
            };
        }
        let answer = self.answer.clone();
        self.reading = true;
        tab.view
            .read(cx)
            .raw()
            .evaluate_script_with_callback(script, move |json| {
                *answer.lock().unwrap() = Some(
                    serde_json::from_str::<String>(&json).unwrap_or_else(|_| "malformed".into()),
                );
            })
            .map_err(|_| "could not inspect fixture document".to_owned())?;
        Ok(false)
    }
    fn advance(
        &mut self,
        view: &mut OrdinaryStartupView,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<bool, String> {
        use PersonalDestination::{Bot, Chat};
        let bot = Kind::Destination(Bot);
        let chat = Kind::Destination(Chat);
        let phrase = if self.reopen {
            "Private Ctrl+Enter"
        } else {
            "Private Enter"
        };
        let dispatch =
            |key: &'static str, window: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
                window.defer(cx, move |window, cx| {
                    window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
                });
            };
        match self.step {
            Step::Draft=>{
                if view.busy() { return Ok(false); }
                let Some(input) = view.composer.fixture_journal_input() else { return Ok(false); };
                if view.appearance.review.as_ref().is_none_or(|r|r.value.enter_to_send==self.reopen) { return Err("unexpected saved send shortcut".into()); }
                input.update(cx, |i,cx|{i.set_value(phrase,window,cx);i.set_selected_range(phrase.len()..phrase.len(),cx);i.focus(window,cx);});
                dispatch(if self.reopen {"enter"}else{"shift-enter"},window,cx);self.step=Step::Newline;
            }
            Step::Newline=>{
                let input=view.composer.fixture_journal_input().ok_or("draft not editable")?;
                if input.read(cx).value().as_ref()!=format!("{phrase}\n"){return Err("native newline shortcut did not insert a line".into())}
                dispatch(if self.reopen {"ctrl-enter"}else{"enter"},window,cx);self.step=Step::Submit;
            }
            Step::Submit=>{
                if view.busy() || !view.messages.iter().any(|m|m.role=="user" && m.text==format!("{phrase}\n")) {return Ok(false);}
                if !self.reopen {view.save_saved_appearance("enterToSend","off",window,cx);}
                self.step=Step::Preference;
            }
            Step::Preference=>{
                if view.busy() || view.appearance.review.as_ref().is_none_or(|r|r.value.enter_to_send) {return Ok(false);}
                if view.appearance.collapsed() != self.reopen {return Err("unexpected saved sidebar setting".into())}
                dispatch("ctrl-,",window,cx); self.step=Step::Settings;
            }
            Step::Settings=>{
                if view.section!=Section::Appearance {return Err("Ctrl+, did not open Settings".into())}
                dispatch("escape",window,cx); self.step=Step::ClosedSettings;
            }
            Step::ClosedSettings=>{
                if view.section!=Section::Code || !view.keyboard.history.is_focused(window) {return Err("Escape did not return focus to chat".into())}
                dispatch("f6",window,cx); self.step=Step::ComposerFocus;
            }
            Step::ComposerFocus=>{
                if !view.composer.focus_input(cx).is_some_and(|f|f.is_focused(window)){return Err("F6 did not focus the composer".into())}
                dispatch("shift-f6",window,cx);self.step=Step::PriorArea;
            }
            Step::PriorArea=>{
                if !view.keyboard.history.is_focused(window){return Err("Shift+F6 did not focus the conversation".into())}
                dispatch("ctrl-b",window,cx);self.step=Step::Sidebar;
            }
            Step::Sidebar=>{
                if view.busy() || view.appearance.collapsed()==self.reopen {return Ok(false)}
                dispatch("ctrl-k",window,cx);self.step=Step::Search;
            }
            Step::Search=>{
                if view.busy(){return Ok(false)}
                if !view.chat_library.is_open() || !view.chat_library.focused(window,cx){return Err("Ctrl+K did not focus chat search".into())}
                dispatch("escape",window,cx); self.step=Step::ClosedSearch;
            }
            Step::ClosedSearch=>{
                if view.chat_library.is_open(){return Err("Escape did not close search".into())}
                dispatch("ctrl-n",window,cx); self.step=Step::NewChat;
            }
            Step::NewChat=>{
                if !view.navigation.new_chat_focused(window,cx){return Err("Ctrl+N did not focus the new chat form".into())}
                dispatch("escape",window,cx); self.step=Step::OpenBot;
            }
            Step::OpenBot=>{
                if view.busy(){return Ok(false);}
                view.section=Section::Personal;view.personal_browser.show_section(true,cx);view.select_personal(Bot,window,cx);
                self.step=if self.reopen{Step::Reopened}else{Step::Write};
            }
            Step::Write=>if self.page(&view.personal_browser,bot,cx,
                "(()=>{const d=document.querySelector('#draft');if(!d||location.pathname!='/bot')return 'pending';if(localStorage.getItem('retained'))return 'unexpected prior storage';d.value='private unsaved draft';window.transient='same document';localStorage.setItem('retained','first process');return 'ready'})()")? {self.step=Step::Hide},
            Step::Hide=>{
                if !view.allow_native_navigation(window,cx){return Err("section navigation declined".into());}
                view.section=Section::Code;self.step=Step::Show;
            }
            Step::Show=>{
                let tab=view.personal_browser.tab(bot).ok_or("hidden tab destroyed")?;
                if tab.state.borrow().visible {return Ok(false)}
                let mut visible=windows::core::BOOL(1);
                unsafe{tab.view.read(cx).raw().controller().IsVisible(&mut visible)}.map_err(|_|"native visibility unavailable")?;
                if visible.as_bool(){return Err("hidden native controller remained visible".into())}
                view.section=Section::Personal;self.step=Step::OpenChat;
            }
            Step::OpenChat=>{
                if !view.personal_browser.visible {return Ok(false)}
                view.select_personal(Chat,window,cx);self.step=Step::Shared;
            }
            Step::Shared=>if self.page(&view.personal_browser,chat,cx,
                "(()=>{if(location.pathname!='/chat'||!document.querySelector('#draft'))return 'pending';return localStorage.getItem('retained')==='first process'?'ready':'lost shared partition'})()")? {self.step=Step::Return},
            Step::Return=>{view.select_personal(Bot,window,cx);self.step=Step::Retained;}
            Step::Retained=>if self.page(&view.personal_browser,bot,cx,
                "(()=>{const d=document.querySelector('#draft');if(!d)return 'pending';return d.value==='private unsaved draft'&&window.transient==='same document'?'ready':'lost retained document'})()")? {self.step=Step::Close},
            Step::Reopened=>if self.page(&view.personal_browser,bot,cx,
                "(()=>{const d=document.querySelector('#draft');if(!d||location.pathname!='/bot')return 'pending';return d.value===''&&!window.transient&&localStorage.getItem('retained')==='first process'?'ready':'cold storage or transient document mismatch'})()")? {self.step=Step::Close},
            Step::Close=>return Ok(view.allow_native_close(window,cx)),
        }
        if view.personal_browser.unknown {
            return Err("unconfirmed controller outcome".into());
        }
        cx.notify();
        Ok(false)
    }
}

#[::core::prelude::v1::test]
#[ignore = "requires a private Windows desktop, four verified inert CLI peers and the original stream corpus"]
#[cfg(debug_assertions)]
fn private_four_stream_window_phase() {
    verify_private_desktop();
    crate::ordinary_startup_view::local_cli::four_stream_window::run();
}

#[::core::prelude::v1::test]
#[ignore = "requires the isolated private Windows desktop operator and a loopback content fixture"]
#[cfg(debug_assertions)]
fn private_saved_reply_window_phase() {
    verify_private_desktop();
    crate::ordinary_startup_view::local_cli::reply_window::run();
}
#[::core::prelude::v1::test]
#[ignore = "requires a disposable original question receipt and the non-input desktop operator"]
#[cfg(debug_assertions)]
fn private_questions_window_phase() {
    verify_private_desktop();
    crate::ordinary_startup_view::local_cli::private_window::run_questions();
}
#[::core::prelude::v1::test]
#[ignore = "requires three disposable chat runtimes and the non-input desktop operator"]
#[cfg(debug_assertions)]
fn private_multichat_window_phase() {
    verify_private_desktop();
    crate::ordinary_startup_view::local_cli::private_window::run();
}
#[::core::prelude::v1::test]
#[ignore = "requires the private Windows desktop operator and inert MSP peer"]
#[cfg(debug_assertions)]
fn private_model_prediction_window_phase() {
    verify_private_desktop();
    crate::ordinary_startup_view::local_cli::prediction_window::run();
}
#[::core::prelude::v1::test]
#[ignore = "requires the private Windows desktop operator and inert MSP peer"]
#[cfg(debug_assertions)]
fn private_connected_composer_window_phase() {
    verify_private_desktop();
    crate::ordinary_startup_view::local_cli::composer_window::run();
}
#[::core::prelude::v1::test]
#[ignore = "requires a disposable private desktop and contained scheduled fixture process"]
#[cfg(debug_assertions)]
fn private_schedule_wake_window_phase() {
    verify_private_desktop();
    crate::ordinary_startup_view::saved_schedules::runtime::private_wake::run(false);
}
#[::core::prelude::v1::test]
#[ignore = "requires the interrupted disposable schedule and fresh native process"]
#[cfg(debug_assertions)]
fn private_schedule_reopen_window_phase() {
    verify_private_desktop();
    crate::ordinary_startup_view::saved_schedules::runtime::private_wake::run(true);
}
#[::core::prelude::v1::test]
#[ignore = "requires the isolated private Windows desktop operator and an original run fixture"]
#[cfg(debug_assertions)]
fn private_saved_run_reports_window_phase() {
    verify_private_desktop();
    crate::ordinary_startup_view::run_report_window::run();
}
#[::core::prelude::v1::test]
#[ignore = "requires the isolated private Windows desktop operator and a loopback content fixture"]
fn private_personal_window_phase() {
    verify_private_desktop();
    let cwd = std::env::current_dir().unwrap();
    let phase = cwd.file_name().and_then(|p| p.to_str()).unwrap();
    assert!(matches!(phase, "first" | "reopen"));
    let base = cwd.parent().unwrap();
    let spec: Fixture =
        serde_json::from_slice(&std::fs::read(base.join("personal-fixture.json")).unwrap())
            .unwrap();
    assert_ne!(spec.port, 0);
    let path = base.join("disposable-profile");
    let reopen = phase == "reopen";
    let args = vec![
        "--ordinary-code".into(),
        if reopen {
            "--existing-native-data-dir"
        } else {
            "--new-native-data-dir"
        }
        .into(),
        path.to_string_lossy().into_owned(),
    ];
    let intent = crate::ordinary_launch_intent(&args).unwrap();
    let profile = Arc::new(
        if reopen {
            OrdinaryProfile::open_existing(intent.profile_request(), intent.scope())
        } else {
            OrdinaryProfile::create(intent.profile_request(), intent.scope())
        }
        .unwrap(),
    );
    let inputs = crate::ordinary_payload::OrdinaryPayload::WindowFixture;
    if !reopen {
        use musebench_platform::ordinary_profile::OrdinarySavedNavigation;
        let _ = WorkspaceStart::prepare(
            intent.profile_request().mode(),
            profile.clone(),
            inputs.clone(),
            intent.owner_generation().to_owned(),
        )
        .unwrap();
        let deadline = || Instant::now() + Duration::from_secs(8);
        let project = OrdinarySavedNavigation::create_project(
            profile.clone(),
            None,
            None,
            "Private native fixture",
            "",
            "",
            deadline(),
        )
        .unwrap();
        OrdinarySavedNavigation::create_manual(
            profile.clone(),
            &project,
            None,
            "Native journal",
            deadline(),
        )
        .unwrap();
    }
    let client_done=cwd.join("original-control-done.json");
    if spec.control_routes {
        assert!(!client_done.exists());
        assert!(!path.join("source-data/native-control/connection.json").exists());
    }
    let sharing = spec.spaces_host.then(|| sharing::SharingProof::prepare(profile.clone(), base, reopen));
    let expected_port = sharing.as_ref().map(sharing::SharingProof::port);
    let WorkspaceStart::Saved(saved) = WorkspaceStart::prepare(
        OrdinaryProfileMode::Existing,
        profile,
        inputs,
        intent.owner_generation().to_owned(),
    )
    .unwrap();
    let result = Arc::new(Mutex::new(None));
    let outcome = result.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1200.), px(850.)),
                        cx,
                    ))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        let mut view = OrdinaryStartupView::new(saved, window, cx);
                        view.personal_browser.default_chat_pending = false;
                        view.personal_browser.fixture_routes = Some(Routes::Fixture {
                            origin: format!("http://127.0.0.1:{}", spec.port),
                        });
                        let (finish, result) = std::sync::mpsc::channel();
                        if let Some(sharing) = sharing {
                            cx.background_executor().spawn(async move {
                                sharing.verify(reopen);
                                let _ = finish.send(());
                            }).detach();
                        } else { finish.send(()).unwrap(); }
                        cx.spawn_in(window, async move |this, cx| {
                            let mut control_started=false;
                            let mut sharing_ready = false;
                            let mut library=collections::FixtureJourney::default();
                            let mut meta=meta::FixtureJourney::default();
                            let mut speech = spec.voice.then(composer::SpeechCheck::default);
                            let clock = Instant::now();
                            let mut run = Journey {
                                step: if spec.viewport_only { Step::OpenBot } else { Step::Draft },
                                reading: false,
                                answer: Default::default(),
                                reopen,
                            };
                            loop {
                                cx.background_executor()
                                    .timer(Duration::from_millis(80))
                                    .await;
                                let finished = this.update_in(cx, |view, window, cx| {
                                    let check = if clock.elapsed() > Duration::from_secs(40) {
                                        Err(format!(
                                            "stage {} timed out: {}",
                                            run.step as usize, view.personal_browser.message
                                        ))
                                    } else if spec.meta_tools {meta.advance(view,window,cx)
                                    } else if spec.collection_tools {
                                        library.advance(view,window,cx)
                                    } else if spec.control_routes {
                                        if !control_started {
                                            control_started=view.enable_private_fixture_control(window,cx);
                                        }
                                        if client_done.is_file() && spec.service_tools {
                                            verify_tool_controllers(&view.personal_browser,cx).map(|()|view.allow_native_close(window,cx))
                                        } else { Ok(client_done.is_file() && view.allow_native_close(window,cx)) }
                                    } else if !sharing_ready {
                                        match result.try_recv() {
                                            Ok(()) if view.section == Section::Code && view.spaces.is_none() => {sharing_ready = true; Ok(false)}
                                            Ok(()) => Err("Spaces was opened before the guest reconnected".into()),
                                            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(false),
                                            Err(_) => Err("The saved guest did not reconnect to this window".into()),
                                        }
                                    } else if let Some(check) = &mut speech {
                                        check.advance(view,reopen,window,cx).map(|done|{if done{speech=None;}false})
                                    } else {
                                        run.advance(view, window, cx).and_then(|done| {
                                            if done && expected_port.is_some() && view.spaces_actor.fixture_sharing_port()!=expected_port {
                                                return Err("Section changes interrupted local Spaces sharing".into());
                                            }
                                            Ok(done)
                                        })
                                    };
                                    match check {
                                        Ok(false) => {
                                            // Once all gestures passed, the normal browser close callback
                                            // can remove this window between fixture polling ticks.
                                            if spec.meta_tools && meta.awaiting_browser_close() && view.personal_browser.closing {
                                                *outcome.lock().unwrap() = Some(Ok(true));
                                            }
                                            false
                                        },
                                        done => {
                                            *outcome.lock().unwrap() = Some(done);
                                            window.remove_window();
                                            true
                                        }
                                    }
                                });
                                if !matches!(finished, Ok(false)) {
                                    break;
                                }
                            }
                        })
                        .detach();
                        view
                    })
                },
            )
            .unwrap();
        });
    assert_eq!(result.lock().unwrap().take(), Some(Ok(true)));
    println!("Personal normal-window {phase} phase passed.");
}
