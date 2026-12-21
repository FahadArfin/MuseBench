use super::private_window::{run_window, write_new};
use super::*;
use musebench_platform::{
    ordinary_profile::OrdinarySavedNavigation, process::with_fixture_primary_msp,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
};

fn original(root: &Path, script: &str, action: &str, arguments: &[&str]) -> Result<Value, String> {
    let output = Command::new("node")
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../test/fixtures")
                .join(script),
        )
        .arg(action)
        .arg(root.join("disposable-profile/source-data"))
        .arg(root.join("disposable-profile/new-projects"))
        .args(arguments)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}
const ACTIONS: &[&str] = &[
    "Choose model and reasoning",
    "Choose Alternate fixture model",
    "Use Alternate fixture model with medium effort",
    "Compose a follow-up",
    "Choose project context files",
    "Attach note.md",
    "Remove note.md from follow-up",
    "Review follow-up",
    "Send reviewed follow-up",
];
struct ComposerJourney {
    root: PathBuf,
    run: PathBuf,
    task: String,
    project: String,
    prompt: String,
    action: usize,
    checked: usize,
    checking: Option<mpsc::Receiver<Result<Value, String>>>,
    until: Instant,
}
impl ComposerJourney {
    fn advance(
        &mut self,
        view: &mut OrdinaryStartupView,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<bool, String> {
        if Instant::now() > self.until || self.run.join("operator-failed.json").is_file() {
            return Err(format!(
                "Composer action {}: {}",
                self.action, view.local_cli.notice
            ));
        }
        if let Some(check) = &self.checking {
            match check.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return Ok(false),
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("Original composer verifier stopped".into())
                }
                Ok(result) => {
                    result?;
                    self.checked = self.action;
                    self.checking = None;
                }
            }
        }
        let request = self.run.join(format!("action-{}.json", self.action));
        if request.exists() {
            if self
                .run
                .join(format!("invoked-{}.json", self.action))
                .exists()
            {
                self.action += 1;
                self.until = Instant::now() + Duration::from_secs(22);
            }
            return Ok(false);
        }
        if view.loading || view.local_cli.running {
            return Ok(false);
        }
        if self.action > 0 && self.action != self.checked {
            let mut release=None;
            let step = match self.action {
                3 => Some("preference"),
                6 => Some("attached-context"),
                7 => Some("removed-context"),
                9 => {
                    let Some((prompt,peer))=view.private_composer_accepted() else {return Ok(false);};
                    self.prompt=prompt;
                    release=Some(peer);
                    Some("change-note")
                }
                _ => None,
            };
            if let Some(step) = step {
                let root = self.root.clone();
                let task = self.task.clone();
                let prompt = self.prompt.clone();
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let checked = original(
                        &root,
                        "native-cold-msp-followup.mjs",
                        step,
                        &[&task, &prompt, "owned-primary-turn"],
                    ).and_then(|receipt|{
                        // Only the disposable peer holds its terminal until this local read.
                        if let Some(peer)=release{
                            peer.models(Instant::now()+Duration::from_secs(8)).map_err(|e|format!("{e:?}"))?;
                        }
                        Ok(receipt)
                    });
                    let _=tx.send(checked);
                });
                self.checking = Some(rx);
                return Ok(false);
            }
        }
        if let Some(label) = ACTIONS.get(self.action) {
            write_new(&request, &json!({"label":label}));
        } else if view.messages.iter().any(|m| {
            m.id == "runtime:owned-assistant-item" && m.text == "Retained follow-up complete Ω."
        }) {
            let observed = self.run.join("observed.json");
            if !observed.is_file() {
                write_new(
                    &observed,
                    &json!({"project":self.project,"task":self.task,"prompt":self.prompt,"actions":self.action}),
                );
            }
            return Ok(view.allow_native_close(w, cx));
        }
        Ok(false)
    }
}
pub(in crate::ordinary_startup_view) fn run() {
    let run = std::env::current_dir().unwrap();
    assert_eq!(run.file_name().unwrap(), "run");
    let root = run.parent().unwrap().to_owned();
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
    let seed = original(&root, "native-cold-navigation.mjs", "seed", &[]).unwrap();
    let project = seed["projects"][1].as_str().unwrap().to_owned();
    let task = OrdinarySavedNavigation::create_disconnected_muse(
        profile.clone(),
        &project,
        seed["chats"][3].as_str(),
        "Connected composer fixture",
        Instant::now() + Duration::from_secs(10),
    )
    .unwrap();
    original(&root, "native-cold-msp-followup.mjs", "seed", &[&task]).unwrap();
    with_fixture_primary_msp(profile.clone(), &project, &task, |peer, grant| {
        let WorkspaceStart::Saved(saved) = WorkspaceStart::prepare(
            OrdinaryProfileMode::Existing,
            profile,
            payload,
            intent.owner_generation().to_owned(),
        )
        .unwrap();
        let mut journey = ComposerJourney {
            root,
            run: run.clone(),
            project: project.clone(),
            task: task.clone(),
            action: 0,
            checked: 0,
            prompt: String::new(),
            checking: None,
            until: Instant::now() + Duration::from_secs(30),
        };
        run_window(
            saved,
            run,
            move |view, w, cx| view.attach_private_window_peer(peer, grant, w, cx),
            move |v, w, cx| journey.advance(v, w, cx),
        );
    });
}
