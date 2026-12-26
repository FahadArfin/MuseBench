use super::*;
#[path = "ordinary_chat_enter_private_test.rs"]
pub(in crate::ordinary_startup_view) mod chat_enter;
use musebench_platform::{
    ordinary_profile::{OrdinarySavedComposer, OrdinarySavedNavigation},
    process::with_fixture_pending_msp,
    windows_services::VerifiedMuseExecutable,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

pub(in crate::ordinary_startup_view) fn write_new(path: &Path, value: &Value) {
    let temporary = path.with_extension("partial");
    let mut file = fs::File::create_new(&temporary).unwrap();
    std::io::Write::write_all(&mut file, &serde_json::to_vec_pretty(value).unwrap()).unwrap();
    file.sync_all().unwrap();
    drop(file);
    assert!(!path.exists());
    fs::rename(temporary, path).unwrap();
}

fn prepare(profile: Arc<OrdinaryProfile>, base: &Path) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = vec![];
    let deadline = || Instant::now() + Duration::from_secs(8);
    for (project, chat, draft) in [
        (
            "premier 月",
            "First window turn",
            "Private-window first chat Ω.",
        ),
        (
            "deuxième",
            "Second window turn",
            "Private-window second chat Ω.",
        ),
        ("Approval fixture", "Approval task", ""),
    ] {
        let last = rows.last();
        let project = OrdinarySavedNavigation::create_project(
            profile.clone(),
            last.map(|v| v.0.as_str()),
            last.map(|v| v.1.as_str()),
            project,
            "",
            "",
            deadline(),
        )
        .unwrap();
        let task = OrdinarySavedNavigation::create_disconnected_muse(
            profile.clone(),
            &project,
            None,
            chat,
            deadline(),
        )
        .unwrap();
        if !draft.is_empty() {
            OrdinarySavedComposer::open(profile.clone(), &project, &task, deadline())
                .unwrap()
                .save_text(draft, "chat", deadline())
                .unwrap();
        }
        rows.push((project, task));
    }
    let seed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-cold-msp-pending.mjs");
    let out = Command::new("node")
        .arg(seed)
        .arg("seed-owned")
        .arg(base.join("disposable-profile/source-data"))
        .arg(base.join("disposable-profile/new-projects"))
        .arg(&rows[2].1)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    rows
}

struct Journey {
    rows: Vec<(String, String)>,
    stage: usize,
    action: usize,
    scope: PathBuf,
    cwd: PathBuf,
    image: Arc<VerifiedMuseExecutable>,
    selection: String,
    prompts: [String; 2],
    pids: [u32; 2],
    clock: Instant,
    last: Instant,
}

pub(in crate::ordinary_startup_view) fn live_pid(path: &Path, folder: &Path) -> Result<u32, String> {
    use windows::{
        core::PWSTR,
        Win32::{
            Foundation::CloseHandle,
            System::Threading::{
                GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };
    let pid: u32 = fs::read_to_string(path)
        .map_err(|e| e.to_string())?
        .trim()
        .parse()
        .map_err(|_| "invalid child PID")?;
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| e.to_string())?;
    let check = (|| {
        let mut code = 0;
        unsafe { GetExitCodeProcess(handle, &mut code) }.map_err(|e| e.to_string())?;
        let mut name = [0u16; 32768];
        let mut len = name.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(name.as_mut_ptr()),
                &mut len,
            )
        }
        .map_err(|e| e.to_string())?;
        let actual = fs::canonicalize(String::from_utf16_lossy(&name[..len as usize]))
            .map_err(|e| e.to_string())?;
        if code != 259
            || actual
                != fs::canonicalize(folder.join("inert-saved-turn.exe"))
                    .map_err(|e| e.to_string())?
        {
            return Err("Child identity or running state changed".into());
        }
        Ok(pid)
    })();
    unsafe {
        let _ = CloseHandle(handle);
    }
    check
}

impl Journey {
    // The operator only invokes the enabled semantic button in this process and window.
    fn press(&mut self, label: &str) -> bool {
        let path = self.cwd.join(format!("action-{}.json", self.action));
        if !path.exists() {
            write_new(&path, &json!({"label":label}));
        }
        false
    }
    fn advance(
        &mut self,
        v: &mut OrdinaryStartupView,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<bool, String> {
        let activity = v.held_chat_activity();
        let selected = |index: usize| {
            v.selected.as_ref().and_then(|s| s.task_id.as_deref())
                == Some(self.rows[index].1.as_str())
        };
        let active = |i: usize| activity.iter().find(|row| row["taskId"] == self.rows[i].1);
        // The normal file owner permits up to 25 seconds for a verified snapshot.
        let stage_limit = if self.stage == 16 { 30 } else { 16 };
        if self.clock.elapsed() > Duration::from_secs(138)
            || self.last.elapsed() > Duration::from_secs(stage_limit)
            || self.cwd.join("operator-failed.json").exists()
        {
            let recent: Vec<_> = v.messages.iter().rev().take(3).map(|m| json!({
                "id":m.id,"role":m.role, "turn":m.turn_id, "autoReady":m.auto_preview_ready,
                "firstLink":m.contains_preview(&m.id,m.response_revision(),0),"feedback":m.is_helpful()
            })).collect();
            return Err(format!(
                "stage {} action {}: {}",
                self.stage,
                self.action,
                json!({
                    "notice":v.local_cli.notice, "status":v.status, "held":activity, "recent":recent,
                    "loading":v.loading, "baseline":v.auto_preview.baseline_for(&v.selected),
                    "previewBlocked":v.message_document_busy(),"composerReady":v.composer.preview_ready(&v.selected),
                    "viewer":v.document_viewer.as_ref().map(|d|d.private_fixture_document_state()),"viewerOpen":v.document_viewer.is_some(),"capture":v.reports.has_reply_capture(&self.prompts[0]),
                    "firstInertProcessWrotePid":self.scope.join("window-first.pid").is_file(),
                    "secondInertProcessWrotePid":self.scope.join("window-second.pid").is_file(),
                    "operatorFailed":self.cwd.join("operator-failed.json").exists()
                })
            ));
        }
        let request = self.cwd.join(format!("action-{}.json", self.action));
        if request.exists() {
            // Invoke can consume a review synchronously. Once dispatched, its
            // acknowledgment is independent of the button's former precondition.
            if self
                .cwd
                .join(format!("invoked-{}.json", self.action))
                .exists()
            {
                self.action += 1;
                self.stage += 1;
                self.last = Instant::now();
                cx.notify();
            }
            return Ok(false);
        }
        let done = match self.stage {
            0 => selected(2) && self.press("Read pending requests"),
            1 => active(2).is_some_and(|r| r["status"] == "waiting") && self.press("premier 月"),
            2 | 6 => {
                let i = usize::from(self.stage == 6);
                if selected(i) && !v.selected_chat_busy() {
                    let owner = v.cli_target().ok_or("Expected selected Muse chat")?;
                    v.local_cli.attempt = v.next_connection_attempt().unwrap();
                    v.local_cli.owner = Some(owner.clone());
                    v.local_cli.selection = self.selection.clone();
                    v.connect_restricted_image(
                        owner,
                        self.image.clone(),
                        MuseImagePicker::private_window_lifetime(&self.selection, w),
                        cx,
                    );
                    true
                } else {
                    false
                }
            }
            3 | 7 => v.local_cli.access.is_some() && self.press("Review for Muse…"),
            4 | 8 => {
                matches!(v.local_cli.review, Some((_, Check::Turn)))
                    && self.press("Send with restricted Muse connection")
            }
            5 => {
                if let Some(run) = active(0)
                    .filter(|r| r["status"] == "working")
                    .and_then(|r| r["runId"].as_str())
                {
                    self.prompts[0] = run.into();
                    self.press("deuxième")
                } else {
                    false
                }
            }
            9 => {
                if let Some(run) = active(1)
                    .filter(|r| r["selected"] == true && r["status"] == "working")
                    .and_then(|r| r["runId"].as_str())
                {
                    if !active(0).is_some_and(|r| {
                        r["selected"] == false
                            && r["status"] == "working"
                            && r["runId"] == self.prompts[0]
                    }) {
                        return Err("First running chat lost on selection".into());
                    }
                    self.prompts[1] = run.into();
                    self.pids = [
                        live_pid(&self.scope.join("window-first.pid"), &self.scope)?,
                        live_pid(&self.scope.join("window-second.pid"), &self.scope)?,
                    ];
                    if self.pids[0] == self.pids[1] || self.prompts[0] == self.prompts[1] {
                        return Err("Expected two independent live processes and receipts".into());
                    }
                    self.press("Waiting for you · Approval fixture · Approval task")
                } else {
                    false
                }
            }
            10 => {
                selected(2)
                    && active(2).is_some_and(|r| {
                        r["runId"] == "75a32058-cd31-4679-9787-2cae4b0b835b"
                            && r["status"] == "waiting"
                    })
                    && self.press("Review approval · read_file")
            }
            11 => self.press("Deny · denied (once)"),
            12 => self.press("Confirm response"),
            13 => {
                selected(2)
                    && v.local_cli
                        .notice
                        .contains("confirmed the response · denied")
                    && self.press("Stop run in deuxième · Second window turn")
            }
            14 => {
                selected(2)
                    && active(1).is_none()
                    && active(0).is_some_and(|r| r["status"] == "working")
                    && self.press("Running · premier 月 · First window turn")
            }
            15 => {
                if selected(0)
                    && !v.loading
                    && v.auto_preview.baseline_for(&v.selected)
                    && active(0)
                        .is_some_and(|r| r["selected"] == true && r["runId"] == self.prompts[0])
                {
                    fs::File::create_new(self.scope.join("window-allow-first-completion"))
                        .map_err(|e| e.to_string())?;
                    true
                } else {
                    false
                }
            }
            16 => {
                selected(0)
                    && v.document_viewer
                        .as_ref()
                        .is_some_and(|v| v.displayed_message_file("README.md"))
                    && self.press("Close document preview")
            }
            17 => {
                selected(0)
                    && active(0).is_none()
                    && v.messages.iter().any(|m| {
                        m.text == "Pinned inert answer Ω. [Readme](README.md)"
                            && m.is_helpful() == Some(false)
                    })
                    && self.press("Like response")
            }
            18 => {
                v.messages.iter().any(|m| {
                    m.text == "Pinned inert answer Ω. [Readme](README.md)"
                        && m.is_helpful() == Some(true)
                }) && self.press("Remove like")
            }
            19 => {
                v.messages.iter().any(|m| {
                    m.text == "Pinned inert answer Ω. [Readme](README.md)"
                        && m.is_helpful() == Some(false)
                }) && self.press("Review changes from this reply")
            }
            20 => {
                if selected(0)
                    && v.reports.has_reply_capture(&self.prompts[0])
                    && active(0).is_none()
                    && v.messages
                        .iter()
                        .any(|m| m.text == "Pinned inert answer Ω. [Readme](README.md)")
                {
                    write_new(
                        &self.cwd.join("observed.json"),
                        &json!({"rows":self.rows,"prompts":self.prompts,"pids":self.pids,"actions":self.action,"selected":self.rows[0].1}),
                    );
                    true
                } else {
                    false
                }
            }
            _ => return Ok(v.allow_native_close(w, cx)),
        };
        if done {
            self.stage += 1;
            self.last = Instant::now();
            cx.notify();
        }
        Ok(false)
    }
}

pub(in crate::ordinary_startup_view) fn run() { scenario(false); }

pub(in crate::ordinary_startup_view) fn run_questions() { scenario(true); }

// Every action below is performed by the external Windows UI Automation
// driver. No test call writes answers, submits decisions or bypasses review.
fn question_window(
    saved: SavedWorkspace, cwd: PathBuf, task: String,
    setup: impl FnOnce(&mut OrdinaryStartupView, &mut Window, &mut Context<OrdinaryStartupView>) + 'static,
) {
    let labels = [
        "Read pending requests",
        "Review questions · Color",
        "Show question source",
        "Show formatted questions",
        "Blue",
        "Collapse questions",
        "Expand questions",
        "Next questions · Language",
        "French",
        "Previous questions · Color · unsent answers",
        "Keep answers and return",
        "Review questions · Color · unsent answers",
        "Review answers",
        "Back to request",
        "Review answers",
        "Confirm response",
    ];
    let mut nth = 0;
    let mut last = Instant::now();
    run_window(saved, cwd.clone(), setup, move |v,w,cx| {
        if cwd.join("operator-failed.json").exists() {
            return Err(format!("Question operator stopped at action {nth}. {}",v.local_cli.notice));
        }
        if last.elapsed() > Duration::from_secs(22) {
            return Err(format!("Question action {nth} expired. {}",v.local_cli.notice));
        }
        if let Some(label) = labels.get(nth) {
            let request = cwd.join(format!("action-{nth}.json"));
            if cwd.join(format!("invoked-{nth}.json")).exists() {
                nth += 1;
                last = Instant::now();
                cx.notify();
            } else if !request.exists() && !v.local_cli.running {
                write_new(&request, &json!({"label":label}));
            }
            return Ok(false);
        }
        if nth == labels.len() {
            if !v.local_cli.notice.contains("confirmed the response · answered") { return Ok(false); }
            write_new(&cwd.join("observed.json"), &json!({"task":task,"actions":nth,"confirmed":true}));
            nth += 1;
        }
        Ok(v.allow_native_close(w,cx))
    });
}

fn scenario(questions: bool) {
    let cwd = std::env::current_dir().unwrap();
    assert_eq!(cwd.file_name().unwrap(), "run");
    let base = cwd.parent().unwrap().to_path_buf();
    let profile_dir = base.join("disposable-profile");
    let intent = crate::ordinary_launch_intent(&[
        "--ordinary-code".into(),
        "--new-native-data-dir".into(),
        profile_dir.to_string_lossy().into_owned(),
    ])
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    let payload = crate::ordinary_payload::OrdinaryPayload::WindowFixture;
    drop(
        WorkspaceStart::prepare(
            OrdinaryProfileMode::New,
            profile.clone(),
            payload.clone(),
            intent.owner_generation().to_owned(),
        )
        .unwrap(),
    );
    let rows = prepare(profile.clone(), &base);
    let approval = rows[2].clone();
    if questions {
        with_fixture_pending_msp(profile.clone(), questions, &approval.0, &approval.1, |peer, grant| {
            let WorkspaceStart::Saved(saved) = WorkspaceStart::prepare(
                OrdinaryProfileMode::Existing, profile, payload, intent.owner_generation().to_owned()
            ).unwrap();
            question_window(saved, cwd, approval.1.clone(),
                move |view, w, cx| view.attach_private_window_peer(peer, grant, w, cx));
        });
        return;
    }
    VerifiedMuseExecutable::with_private_window_saved_turn(|image, selection, folder| {
        let selection = selection.to_owned();
        let scope = folder.to_path_buf();
        with_fixture_pending_msp(profile.clone(), questions, &approval.0, &approval.1, |peer, grant| {
            let WorkspaceStart::Saved(saved) = WorkspaceStart::prepare(
                OrdinaryProfileMode::Existing,
                profile,
                payload,
                intent.owner_generation().to_owned(),
            )
            .unwrap();
            let mut journey = Journey {
                rows,
                action: 0,
                stage: 0,
                scope,
                cwd: cwd.clone(),
                image,
                selection,
                prompts: Default::default(),
                pids: [0, 0],
                clock: Instant::now(),
                last: Instant::now(),
            };
            run_window(
                saved,
                cwd,
                move |view, w, cx| view.attach_private_window_peer(peer, grant, w, cx),
                move |v, w, cx| journey.advance(v, w, cx),
            );
        });
    });
}

pub(in crate::ordinary_startup_view) fn run_window(
    saved: SavedWorkspace,
    cwd: PathBuf,
    setup: impl FnOnce(&mut OrdinaryStartupView, &mut Window, &mut Context<OrdinaryStartupView>)
        + 'static,
    mut advance: impl FnMut(
            &mut OrdinaryStartupView,
            &mut Window,
            &mut Context<OrdinaryStartupView>,
        ) -> Result<bool, String>
        + 'static,
) {
    let result = Arc::new(Mutex::new(None));
    let received = result.clone();
    let outcome_dir = cwd.clone();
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
                        size(px(1420.), px(1000.)),
                        cx,
                    ))),
                    ..Default::default()
                },
                cx,
                move |w, cx| {
                    cx.new(|cx| {
                        let mut view = OrdinaryStartupView::new(saved, w, cx);
                        setup(&mut view, w, cx);
                        cx.spawn_in(w, async move |this, cx| loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(75))
                                .await;
                            let stop = this.update_in(cx, |view, w, cx| {
                                if cwd.join("failure.json").exists() {
                                    if view.allow_native_close(w, cx) {
                                        w.remove_window();
                                        return true;
                                    }
                                    return false;
                                }
                                let done = advance(view, w, cx);
                                if matches!(done, Ok(false)) {
                                    return false;
                                }
                                if let Err(error) = &done {
                                    write_new(&cwd.join("failure.json"), &json!({"error":error}));
                                }
                                let passed = done.is_ok();
                                *received.lock().unwrap() = Some(done);
                                if !passed {
                                    if let Some(cancel) = view.local_cli.turn.stop_signal() {
                                        cancel.store(true, std::sync::atomic::Ordering::Release);
                                    }
                                    if !view.allow_native_close(w, cx) {
                                        return false;
                                    }
                                }
                                w.remove_window();
                                true
                            });
                            if !matches!(stop, Ok(false)) {
                                break;
                            }
                        })
                        .detach();
                        view
                    })
                },
            )
            .unwrap();
        });
    // The ordinary drain callback can close the window before the next fixture tick.
    // Require the actual observed postimage, and propagate any earlier failure.
    assert!(
        outcome_dir.join("observed.json").is_file() && !outcome_dir.join("failure.json").exists(),
        "window did not confirm all actions: {:?}",
        result.lock().unwrap().take()
    );
}
