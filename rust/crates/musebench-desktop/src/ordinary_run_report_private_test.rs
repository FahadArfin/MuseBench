use super::local_cli::private_window::{run_window, write_new};
use super::*;
use serde_json::{json, Value};
use std::{path::Path, process::Command};

pub(in crate::ordinary_startup_view) fn run() {
    let run = std::env::current_dir().unwrap();
    assert_eq!(run.file_name().unwrap(), "run");
    let root = run.parent().unwrap().to_owned();
    let dir = root.join("disposable-profile");
    let intent = crate::ordinary_launch_intent(&[
        "--ordinary-code".into(),
        "--new-native-data-dir".into(),
        dir.to_string_lossy().into_owned(),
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
    let original = Command::new("node")
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../test/fixtures/native-saved-run-report.mjs"),
        )
        .arg(dir.join("source-data"))
        .arg(dir.join("new-projects"))
        .output()
        .unwrap();
    assert!(
        original.status.success(),
        "{}",
        String::from_utf8_lossy(&original.stderr)
    );
    let saved: Value = serde_json::from_slice(&original.stdout).unwrap();
    let WorkspaceStart::Saved(workspace) = WorkspaceStart::prepare(
        OrdinaryProfileMode::Existing,
        profile,
        payload,
        intent.owner_generation().into(),
    )
    .unwrap();
    let expected = saved["report"]["prepared"].clone();
    let source = &expected["sources"][0];
    let values = vec![
        "12,345 input tokens · 678 output tokens · 3 model calls".to_owned(),
        "docs:guide · project · 41 of 120 bytes · Partial load".into(),
        format!(
            "Request SHA-256 · {}",
            expected["promptHash"].as_str().unwrap()
        ),
        format!(
            "Workspace revision · {}",
            expected["revision"].as_str().unwrap()
        ),
        format!(
            "{} · {} characters · {}",
            source["path"].as_str().unwrap(),
            source["characters"],
            source["hash"].as_str().unwrap()
        ),
    ];
    let mut phase = 0;
    let until = Instant::now() + Duration::from_secs(60);
    run_window(
        workspace,
        run.clone(),
        |_, _, _| {},
        move |view, w, cx| {
            if Instant::now() > until || run.join("operator-failed.json").exists() {
                return Err(format!("No saved report response at {phase}"));
            }
            if view.loading
                || view.selected.as_ref().and_then(|s| s.task_id.as_deref())
                    != saved["task"].as_str()
            {
                return Ok(false);
            }
            let request = run.join(format!("action-{phase}.json"));
            if run.join(format!("invoked-{phase}.json")).exists() {
                phase += 1;
                return Ok(false);
            }
            if request.exists() {
                return Ok(false);
            }
            match phase {
                0 => write_new(&request, &json!({"label":"Last run usage"})),
                1 => write_new(&request, &json!({"label":"Last prepared request receipt"})),
                2 => write_new(&request, &json!({"reportFields":values})),
                3 => write_new(&request, &json!({"label":"Close last run usage"})),
                4 => write_new(&request, &json!({"label":"Tool activity"})),
                5 => write_new(&request, &json!({"label":"Read file · completed"})),
                6 => write_new(
                    &request,
                    &json!({"toolOutput":"Original public tool output Ω."}),
                ),
                7 => write_new(&request, &json!({"label":"Saved command results"})),
                8 => write_new(
                    &request,
                    &json!({"commandField":"PowerShell · Failed · exit -1073741819 · result 1 of 2"}),
                ),
                9 => write_new(&request, &json!({"label":"Next command output page"})),
                10 => write_new(
                    &request,
                    &json!({"commandField":"😀\nRecorded shell output Ω."}),
                ),
                11 => write_new(&request, &json!({"label":"Next command result"})),
                12 => write_new(
                    &request,
                    &json!({"commandField":"PowerShell · Completed · exit 0 · result 2 of 2"}),
                ),
                _ => {
                    write_new(
                        &run.join("observed.json"),
                        &json!({"task":saved["task"],"project":saved["project"],"fields":values,"report":saved["report"],"commands":saved["commands"]}),
                    );
                    return Ok(view.allow_native_close(w, cx));
                }
            }
            Ok(false)
        },
    );
}
