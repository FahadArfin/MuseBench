use super::private_window::{live_pid, write_new};
use super::*;
use musebench_platform::{
    ordinary_profile::{OrdinarySavedComposer, OrdinarySavedNavigation},
    windows_services::VerifiedMuseExecutable,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn seed(profile: &Arc<OrdinaryProfile>) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = Vec::new();
    let deadline = || Instant::now() + Duration::from_secs(8);
    for i in 0..4 {
        let prior = rows.last();
        let project = OrdinarySavedNavigation::create_project(
            profile.clone(),
            prior.map(|p| p.0.as_str()),
            prior.map(|p| p.1.as_str()),
            &format!("Stream project {i}"),
            "",
            "",
            deadline(),
        )
        .unwrap();
        let task = OrdinarySavedNavigation::create_disconnected_muse(
            profile.clone(),
            &project,
            None,
            &format!("Four-stream chat {i}"),
            deadline(),
        )
        .unwrap();
        OrdinarySavedComposer::open(profile.clone(), &project, &task, deadline())
            .unwrap()
            .save_text(
                &format!("Four-stream presentation fixture channel {i}."),
                "chat",
                deadline(),
            )
            .unwrap();
        rows.push((project, task));
    }
    rows
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Select(usize),
    Connect(usize),
    Review(usize),
    Submit(usize),
    Accepted(usize),
    Switch(usize),
    Read(usize),
    Final,
}
struct Journey {
    cwd: PathBuf,
    peer_dir: PathBuf,
    rows: Vec<(String, String)>,
    image: Arc<VerifiedMuseExecutable>,
    selection: String,
    step: Step,
    previous: Option<Step>,
    changed: Instant,
    request: usize,
    start: Instant,
    stream_start: Option<Instant>,
    pids: Vec<u32>,
}
impl Journey {
    fn action(&mut self, spec: Value, next: Step) {
        let output = self.cwd.join(format!("action-{}.json", self.request));
        if !output.exists() {
            write_new(&output, &spec);
        }
        if self
            .cwd
            .join(format!("invoked-{}.json", self.request))
            .is_file()
        {
            self.request += 1;
            self.step = next;
        }
    }
    fn advance(
        &mut self,
        v: &mut OrdinaryStartupView,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<bool, String> {
        if self.previous != Some(self.step) {
            self.previous = Some(self.step);
            self.changed = Instant::now();
        }
        if self.start.elapsed() > Duration::from_secs(178)
            || self.changed.elapsed() > Duration::from_secs(23)
            || self.cwd.join("operator-failed.json").is_file()
            || matches!(self.step, Step::Accepted(_)) && v.local_cli.uncertain
        {
            return Err(format!(
                "Four-stream window stopped at {:?}, action {}, held {}. UI status: {}",
                self.step,
                self.request,
                v.held_chat_activity().len(),
                v.local_cli.notice
            ));
        }
        let selected = |i: usize| {
            v.selected.as_ref().and_then(|s| s.task_id.as_deref()) == Some(self.rows[i].1.as_str())
        };
        // The acknowledgment may arrive after the normal button has already
        // consumed its own precondition. Advance the outstanding action first.
        if self
            .cwd
            .join(format!("action-{}.json", self.request))
            .exists()
        {
            let next = match self.step {
                Step::Select(i) => Step::Connect(i),
                Step::Review(i) => Step::Submit(i),
                Step::Submit(i) => Step::Accepted(i),
                Step::Switch(i) => Step::Read(i),
                Step::Read(i) if i < 7 => Step::Switch(i + 1),
                Step::Read(_) => Step::Final,
                _ => return Err("Unexpected outstanding stream action".into()),
            };
            self.action(Value::Null, next);
            return Ok(false);
        }
        match self.step {
            Step::Select(i) => self.action(
                json!({"label":format!("Stream project {i}")}),
                Step::Connect(i),
            ),
            Step::Connect(i) if selected(i) && !v.selected_chat_busy() => {
                let owner = v.cli_target().ok_or("Selected chat is unavailable")?;
                v.local_cli.attempt = v
                    .next_connection_attempt()
                    .ok_or("Connection owner limit")?;
                v.local_cli.owner = Some(owner.clone());
                v.local_cli.selection = self.selection.clone();
                v.connect_restricted_image(
                    owner,
                    self.image.clone(),
                    MuseImagePicker::private_window_lifetime(&self.selection, w),
                    cx,
                );
                self.step = Step::Review(i);
            }
            Step::Review(i) if selected(i) && v.local_cli.access.is_some() => {
                self.action(json!({"label":"Review for Muse…"}), Step::Submit(i))
            }
            Step::Submit(i)
                if selected(i) && matches!(v.local_cli.review, Some((_, Check::Turn))) =>
            {
                self.action(
                    json!({"label":"Send with restricted Muse connection"}),
                    Step::Accepted(i),
                );
            }
            Step::Accepted(i) if selected(i) => {
                let active = v.held_chat_activity();
                if active
                    .iter()
                    .any(|r| r["taskId"] == self.rows[i].1 && r["status"] == "working")
                {
                    self.pids.push(live_pid(
                        &self.peer_dir.join(format!("four-{i}.pid")),
                        &self.peer_dir,
                    )?);
                    if i < 3 {
                        self.step = Step::Select(i + 1);
                    } else {
                        if active.len() != 4
                            || !self.rows.iter().all(|row| {
                                active
                                    .iter()
                                    .any(|r| r["taskId"] == row.1 && r["status"] == "working")
                            })
                        {
                            return Err("Four independent accepted chat owners are required".into());
                        }
                        let epoch = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap()
                            .as_millis()
                            + 500;
                        write_new(&self.peer_dir.join("four-start-at"), &json!(epoch as u64));
                        self.stream_start = Some(Instant::now() + Duration::from_millis(500));
                        write_new(
                            &self.cwd.join("four-start.json"),
                            &json!({"epochMs":epoch as u64,"owners":active,"pids":self.pids}),
                        );
                        self.step = Step::Switch(0);
                    }
                }
            }
            Step::Switch(n)
                if self
                    .stream_start
                    .is_some_and(|t| t.elapsed() >= Duration::from_secs(3 + n as u64 * 15)) =>
            {
                self.action(
                    json!({"label":format!("Stream project {}",n%4)}),
                    Step::Read(n),
                );
            }
            Step::Read(n) if selected(n % 4) => {
                self.action(
                    json!({"witness":n%4}),
                    if n == 7 {
                        Step::Final
                    } else {
                        Step::Switch(n + 1)
                    },
                );
            }
            Step::Final
                if self.stream_start.unwrap().elapsed() >= Duration::from_secs(120)
                    && self.rows.iter().all(|row| {
                        !v.held_chat_activity().iter().any(|r| r["taskId"] == row.1)
                    }) =>
            {
                // Closing may initiate cleanup. Evaluate it once after the
                // stream conditions and wait for explicit owner confirmation.
                if !v.allow_native_close(w, cx) {
                    return Ok(false);
                }
                write_new(
                    &self.cwd.join("four-source.json"),
                    &json!({"tasks":self.rows.iter().map(|r|&r.1).collect::<Vec<_>>(),
                    "projects":self.rows.iter().map(|r|&r.0).collect::<Vec<_>>(),
                    "pids":self.pids,"actions":self.request,"elapsedMs":self.stream_start.unwrap().elapsed().as_millis()}),
                );
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}

pub(in crate::ordinary_startup_view) fn run() {
    let cwd = std::env::current_dir().unwrap();
    let base = cwd.parent().unwrap();
    let profile_path = base.join("disposable-profile");
    let intent = crate::ordinary_launch_intent(&[
        "--ordinary-code".into(),
        "--new-native-data-dir".into(),
        profile_path.to_string_lossy().into_owned(),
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
            intent.owner_generation().into(),
        )
        .unwrap(),
    );
    let rows = seed(&profile);
    VerifiedMuseExecutable::with_private_window_saved_turn(|image, selection, folder| {
        for n in 0..4 {
            for suffix in ["start", "updates", "finish"] {
                let leaf = format!("four-{n}-{suffix}");
                let source = base.join(&leaf);
                assert!(
                    fs::symlink_metadata(&source).unwrap().is_file()
                        && fs::metadata(&source).unwrap().len() <= 2 * 1024 * 1024
                );
                fs::copy(source, folder.join(&leaf)).unwrap();
            }
        }
        let WorkspaceStart::Saved(saved) = WorkspaceStart::prepare(
            OrdinaryProfileMode::Existing,
            profile,
            payload,
            intent.owner_generation().into(),
        )
        .unwrap();
        let mut journey = Journey {
            cwd: cwd.clone(),
            peer_dir: folder.into(),
            rows,
            image,
            selection: selection.to_owned(),
            step: Step::Select(0),
            previous: None,
            changed: Instant::now(),
            request: 0,
            start: Instant::now(),
            stream_start: None,
            pids: Vec::new(),
        };
        let output = cwd.clone();
        gpui_kit::application()
            .with_assets(gpui_kit::assets::Assets)
            .run(move |cx| {
                gpui_kit::init(cx);
                cx.on_window_closed(|cx, _| {
                    if cx.windows().is_empty() {
                        cx.quit();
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
                            let view = OrdinaryStartupView::new(saved, w, cx);
                            cx.spawn_in(w, async move |this, cx| {
                                loop {
                                    cx.background_executor()
                                        .timer(Duration::from_millis(75))
                                        .await;
                                    let stop = this.update_in(cx, |v, w, cx| {
                                        if output.join("failure.json").exists() {
                                            if v.allow_native_close(w, cx) {
                                                w.remove_window();
                                                return true;
                                            }
                                            return false;
                                        }
                                        match journey.advance(v, w, cx) {
                                            Ok(true) => {
                                                w.remove_window();
                                                true
                                            }
                                            Ok(false) => false,
                                            Err(e) => {
                                                write_new(
                                                    &output.join("failure.json"),
                                                    &json!({"reason":e}),
                                                );
                                                false
                                            }
                                        }
                                    });
                                    if stop.unwrap_or(true) {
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
        assert!(
            cwd.join("four-source.json").is_file() && !cwd.join("failure.json").exists(),
            "Four-stream window did not complete"
        );
    });
}
