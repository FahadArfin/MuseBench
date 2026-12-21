use super::*;
use crate::ordinary_startup_view::local_cli::private_window::{live_pid, run_window, write_new};
use musebench_platform::ordinary_profile::OrdinarySavedNavigation;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
};

fn original(root: &Path, name: &str, phase: &str, args: &[&str]) -> Result<Value, String> {
    let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures")
        .join(name);
    let status = Command::new("node")
        .arg(entry)
        .arg(phase)
        .arg(root.join("disposable-profile/source-data"))
        .arg(root.join("disposable-profile/new-projects"))
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !status.status.success() {
        return Err(String::from_utf8_lossy(&status.stderr).into_owned());
    }
    serde_json::from_slice(&status.stdout).map_err(|e| e.to_string())
}
const WAKE: &[&str] = &[
    "Show scheduled chats",
    "Review resuming in this window",
    "I acknowledge these scheduled runs",
    "Resume reviewed schedule in this window",
    "Next schedule",
    "Review resuming in this window",
    "I acknowledge these scheduled runs",
    "Resume reviewed schedule in this window",
];
const REOPEN: &[&str] = &[
    "Show scheduled chats",
    "Next schedule",
    "Record interrupted outcome and pause",
    "Refresh scheduled chats",
];
struct Journey {
    root: PathBuf,
    run: PathBuf,
    chat: String,
    project: String,
    occurrence: String,
    child: u32,
    step: usize,
    checked: usize,
    pending: Option<mpsc::Receiver<Result<Value, String>>>,
    opened: Instant,
    end: Instant,
    image: Option<(Arc<VerifiedMuseExecutable>, String, PathBuf)>,
}
impl Journey {
    fn observe(
        &mut self,
        v: &mut OrdinaryStartupView,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<bool, String> {
        if Instant::now() > self.end || self.run.join("operator-failed.json").exists() {
            return Err(format!(
                "Schedule step {}: {}. {}",
                self.step, v.schedule_runtime.message, v.schedule_pane.status
            ));
        }
        if let Some(observing) = self.pending.as_ref() {
            match observing.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return Ok(false),
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("Original schedule verifier stopped".into())
                }
                Ok(result) => {
                    let verified = result?;
                    self.checked = self.step;
                    self.pending = None;
                    if self.image.is_some() && self.step == WAKE.len() {
                        let crash = self.run.join("abrupt.json");
                        write_new(
                            &crash,
                            &json!({"selected":self.chat,"project":self.project,"occurrence":self.occurrence,"childPid":self.child,"original":verified,"actions":self.step}),
                        );
                        // The private operator checks this Job and its live child before stopping it.
                        return Ok(false);
                    }
                }
            }
        }
        if self.run.join("abrupt.json").exists() {
            return Ok(false);
        }
        let request = self.run.join(format!("action-{}.json", self.step));
        if request.is_file() {
            if self
                .run
                .join(format!("invoked-{}.json", self.step))
                .exists()
            {
                self.step += 1;
                self.end = Instant::now() + Duration::from_secs(65);
            }
            return Ok(false);
        }
        if v.loading
            || v.schedule_pane.pending
            || v.schedule_runtime.arming
            || (v.schedule_runtime.ticking && self.image.is_none())
        {
            return Ok(false);
        }
        if v.selected.as_ref().and_then(|s| s.task_id.as_deref()) != Some(&self.chat) {
            return Err("Scheduled background work changed the current chat".into());
        }
        let phase = if let Some((image, selection, folder)) = &self.image {
            if matches!(self.step, 3 | 7) {
                if !v.schedule_runtime.review_current(v)
                    || !v
                        .schedule_runtime
                        .review
                        .as_ref()
                        .is_some_and(|r| r.consent)
                {
                    return Ok(false);
                }
                if v.schedule_runtime.chosen.is_none() {
                    v.schedule_runtime.chosen = Some(Selected {
                        image: image.clone(),
                        selection: selection.clone(),
                        picker: MuseImagePicker::private_window_lifetime(selection, w),
                    });
                    cx.notify();
                }
            }
            if self.step == 4 && self.checked != 4 {
                if v.schedule_runtime.timer.is_some()
                    || !v
                        .schedule_pane
                        .page
                        .as_ref()
                        .and_then(|p| p.rows().first())
                        .is_some_and(|r| r.recent.first().is_some_and(|s| s.0 == "skipped"))
                {
                    return Ok(false);
                }
                Some("expired")
            } else if self.step == WAKE.len() && self.checked != self.step {
                let Some(id) = v
                    .schedule_runtime
                    .timer
                    .as_ref()
                    .and_then(|t| t.current_run())
                else {
                    return Ok(false);
                };
                let marker = folder.join("first.pid");
                if !marker.is_file() {
                    return Ok(false);
                }
                self.child = live_pid(&marker, folder)?;
                self.occurrence = id;
                Some("issued")
            } else {
                None
            }
        } else if self.step == 2 && self.checked != self.step {
            if self.opened.elapsed() < Duration::from_secs(16) {
                return Ok(false);
            }
            let interrupted = v
                .schedule_pane
                .page
                .as_ref()
                .and_then(|p| p.rows().get(1))
                .is_some_and(|row| row.interrupted);
            if v.schedule_runtime.present() || !interrupted {
                return Err("The interrupted occurrence changed before review".into());
            }
            Some("pending-reopen")
        } else if self.step == REOPEN.len() && self.checked != self.step {
            if v.schedule_runtime.present()
                || !v
                    .schedule_pane
                    .page
                    .as_ref()
                    .and_then(|p| p.rows().get(1))
                    .is_some_and(|r| {
                        !r.enabled
                            && !r.interrupted
                            && r.recent.first().is_some_and(|s| s.0 == "uncertain")
                    })
            {
                return Ok(false);
            }
            Some("recovered")
        } else {
            None
        };
        if let Some(phase) = phase {
            let root = self.root.clone();
            let chat = self.chat.clone();
            let run = self.occurrence.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(original(
                    &root,
                    "native-schedule-wake.mjs",
                    phase,
                    &[&chat, &run],
                ));
            });
            self.pending = Some(rx);
            return Ok(false);
        }
        let actions = if self.image.is_some() { WAKE } else { REOPEN };
        if let Some(label) = actions.get(self.step) {
            write_new(&request, &json!({"label":label}));
        } else if self.image.is_none() && self.checked == self.step {
            let observed = self.run.join("observed.json");
            if !observed.exists() {
                write_new(
                    &observed,
                    &json!({"selected":self.chat,"project":self.project,"occurrence":self.occurrence,"actions":self.step}),
                );
            }
            return Ok(v.allow_native_close(w, cx));
        }
        Ok(false)
    }
}
pub(in crate::ordinary_startup_view) fn run(reopen: bool) {
    let run = std::env::current_dir().unwrap();
    assert_eq!(
        run.file_name().unwrap(),
        if reopen { "reopen" } else { "run" }
    );
    let root = run.parent().unwrap().to_owned();
    let inten = crate::ordinary_launch_intent(&[
        "--ordinary-code".into(),
        if reopen {
            "--existing-native-data-dir"
        } else {
            "--new-native-data-dir"
        }
        .into(),
        root.join("disposable-profile")
            .to_string_lossy()
            .into_owned(),
    ])
    .unwrap();
    let profile = Arc::new(
        if reopen {
            OrdinaryProfile::open_existing(inten.profile_request(), inten.scope())
        } else {
            OrdinaryProfile::create(inten.profile_request(), inten.scope())
        }
        .unwrap(),
    );
    let payload = crate::ordinary_payload::OrdinaryPayload::WindowFixture;
    let project;
    let chat;
    let occurrence;
    if reopen {
        let crash: Value =
            serde_json::from_slice(&std::fs::read(root.join("run/abrupt.json")).unwrap()).unwrap();
        project = crash["project"].as_str().unwrap().to_owned();
        chat = crash["selected"].as_str().unwrap().to_owned();
        occurrence = crash["occurrence"].as_str().unwrap().to_owned();
    } else {
        drop(
            WorkspaceStart::prepare(
                OrdinaryProfileMode::New,
                profile.clone(),
                payload.clone(),
                inten.owner_generation().to_owned(),
            )
            .unwrap(),
        );
        let seed = original(&root, "native-cold-navigation.mjs", "seed", &[]).unwrap();
        project = seed["projects"][1].as_str().unwrap().to_owned();
        chat = OrdinarySavedNavigation::create_disconnected_muse(
            profile.clone(),
            &project,
            seed["chats"][3].as_str(),
            "Preserve my scheduled-work draft",
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
        original(&root, "native-cold-exec-turn.mjs", "seed", &[&chat]).unwrap();
        occurrence = String::new();
    }
    let start = |image: Option<(Arc<VerifiedMuseExecutable>, String, PathBuf)>| {
        if !reopen {
            original(&root, "native-schedule-wake.mjs", "seed", &[&chat]).unwrap();
        }
        let WorkspaceStart::Saved(saved) = WorkspaceStart::prepare(
            OrdinaryProfileMode::Existing,
            profile,
            payload,
            inten.owner_generation().to_owned(),
        )
        .unwrap();
        let mut journey = Journey {
            root,
            run: run.clone(),
            chat,
            project,
            occurrence,
            child: 0,
            step: 0,
            checked: 0,
            pending: None,
            opened: Instant::now(),
            end: Instant::now() + Duration::from_secs(45),
            image,
        };
        run_window(
            saved,
            run,
            |_, _, _| {},
            move |v, w, cx| journey.observe(v, w, cx),
        );
    };
    if reopen {
        start(None);
    } else {
        VerifiedMuseExecutable::with_private_window_saved_turn(|i, s, f| {
            start(Some((i, s.into(), f.into())))
        });
    }
}
