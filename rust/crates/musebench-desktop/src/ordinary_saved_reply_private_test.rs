// Normal reply controls with one original-controller completion in an isolated workspace.
use super::private_window::{run_window, write_new};
use super::*;
use musebench_platform::ordinary_profile::OrdinarySavedNavigation;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
};

struct Replies {
    root: PathBuf,
    run: PathBuf,
    project: String,
    task: String,
    emitted: Option<mpsc::Receiver<Result<Value, String>>>,
    receipt: String,
    step: usize,
    action: usize,
    deadline: Instant,
}
impl Replies {
    fn press(&self, label: &str) {
        write_new(
            &self.run.join(format!("action-{}.json", self.action)),
            &json!({"label":label}),
        );
    }
    fn advance(
        &mut self,
        v: &mut OrdinaryStartupView,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<bool, String> {
        if Instant::now() > self.deadline || self.run.join("operator-failed.json").exists() {
            return Err(format!(
                "reply step {} action {}: {}",
                self.step,
                self.action,
                json!({"status":v.status,"viewer":v.document_viewer.as_ref().map(|d| d.private_fixture_document_state()),
                  "baseline":v.auto_preview.baseline_for(&v.selected),"busy":v.message_document_busy(),"composerReady":v.composer.preview_ready(&v.selected),
                  "history":v.messages.iter().map(|m|json!([m.id,m.role,m.auto_preview_ready,m.is_helpful()])).collect::<Vec<_>>(),
                  "capture":v.reports.has_reply_capture(&self.receipt)})
            ));
        }
        if self
            .run
            .join(format!("action-{}.json", self.action))
            .is_file()
        {
            if self
                .run
                .join(format!("invoked-{}.json", self.action))
                .is_file()
            {
                self.action += 1;
                self.step += 1;
                self.deadline = Instant::now() + Duration::from_secs(18);
            }
            return Ok(false);
        }
        let selected = v.selected.as_ref().and_then(|s| s.task_id.as_deref());
        let reply = v.messages.iter().find(|m| m.id == "runtime:reply-note");
        match self.step {
            0 if selected == Some(&self.task)
                && !v.loading
                && v.auto_preview.baseline_for(&v.selected)
                && v.composer.preview_ready(&v.selected)
                && v.appearance.review.is_some() =>
            {
                if v.document_viewer.is_some() || reply.is_some() {
                    return Err("Historical document opened before the new reply".into());
                }
                let args = [
                    self.root.clone(),
                    self.project.clone().into(),
                    self.task.clone().into(),
                ];
                let (sender, receiving) = mpsc::channel();
                self.emitted = Some(receiving);
                std::thread::spawn(move || {
                    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../../test/fixtures/native-saved-reply-window.mjs");
                    let result = Command::new("node")
                        .arg(script)
                        .arg("emit")
                        .args(args)
                        .output()
                        .map_err(|e| e.to_string())
                        .and_then(|out| {
                            if !out.status.success() {
                                return Err(String::from_utf8_lossy(&out.stderr).into_owned());
                            }
                            serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
                        });
                    let _ = sender.send(result);
                });
                self.step += 1;
            }
            1 => {
                let result = match self.emitted.as_ref().unwrap().try_recv() {
                    Err(mpsc::TryRecvError::Empty) => return Ok(false),
                    Err(_) => return Err("Original fixture owner exited without a result".into()),
                    Ok(v) => v?,
                };
                if result["taskId"] != self.task
                    || result["projectId"] != self.project
                    || result["message"] != "runtime:reply-note"
                {
                    return Err("Original fixture completed a different task or reply".into());
                }
                self.receipt = result["run"]
                    .as_str()
                    .ok_or("Missing original run id")?
                    .to_owned();
                self.emitted = None;
                v.read_history(false, w, cx);
                self.step += 1;
                self.deadline = Instant::now() + Duration::from_secs(33);
            }
            2 if v
                .document_viewer
                .as_ref()
                .is_some_and(|d| d.displayed_message_file("reply-note.md")) =>
            {
                self.press("Close document preview")
            }
            3 if v.document_viewer.is_none()
                && reply.and_then(|m| m.is_helpful()) == Some(false) =>
            {
                self.press("Like response")
            }
            4 if reply.and_then(|m| m.is_helpful()) == Some(true) => self.press("Remove like"),
            5 if reply.and_then(|m| m.is_helpful()) == Some(false) => {
                self.press("Review changes from this reply")
            }
            6 if v.reports.has_reply_capture(&self.receipt) => self.press("Hide run changes"),
            7 if !v.reports.has_reply_capture(&self.receipt) => self.press("Fork from here"),
            8 => self.press("Create and open linked chat"),
            9 if selected.is_some() && selected != Some(self.task.as_str()) && !v.loading => {
                write_new(
                    &self.run.join("observed.json"),
                    &json!({"project":self.project,"task":self.task,"child":selected,"run":self.receipt,"actions":self.action}),
                );
                self.step += 1;
            }
            10 => return Ok(v.allow_native_close(w, cx)),
            _ => {}
        }
        Ok(false)
    }
}
pub(in crate::ordinary_startup_view) fn run() {
    let cwd = std::env::current_dir().unwrap();
    assert_eq!(cwd.file_name().unwrap(), "run");
    let root = cwd.parent().unwrap().to_owned();
    let scope = fs::canonicalize(std::env::var_os("CARGO_TARGET_DIR").unwrap())
        .unwrap()
        .join("private-window-proofs");
    assert_eq!(fs::canonicalize(root.parent().unwrap()).unwrap(), scope);
    assert!(root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("reply-"));
    let intent = crate::ordinary_launch_intent(&[
        "--ordinary-code".into(),
        "--new-native-data-dir".into(),
        root.join("disposable-profile")
            .to_string_lossy()
            .into_owned(),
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
    let deadline = || Instant::now() + Duration::from_secs(10);
    let project = OrdinarySavedNavigation::create_project(
        profile.clone(),
        None,
        None,
        "Reply window",
        "",
        "",
        deadline(),
    )
    .unwrap();
    let task = OrdinarySavedNavigation::create_disconnected_muse(
        profile.clone(),
        &project,
        None,
        "Reply history",
        deadline(),
    )
    .unwrap();
    let WorkspaceStart::Saved(saved) = WorkspaceStart::prepare(
        OrdinaryProfileMode::Existing,
        profile,
        payload,
        intent.owner_generation().to_owned(),
    )
    .unwrap();
    let mut state = Replies {
        root,
        run: cwd.clone(),
        project,
        task,
        receipt: String::new(),
        emitted: None,
        step: 0,
        action: 0,
        deadline: Instant::now() + Duration::from_secs(35),
    };
    run_window(
        saved,
        cwd,
        |_, _, _| {},
        move |v, w, cx| state.advance(v, w, cx),
    );
}
