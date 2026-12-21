// Exercise the ordinary saved composer with a verified inert CLI and a real window.
use super::private_window::{run_window, write_new};
use super::*;
use musebench_platform::{
    ordinary_profile::SavedAppearance, windows_services::VerifiedMuseExecutable,
};
use serde_json::{Value, json};
use std::{path::Path, process::Command};

pub(in crate::ordinary_startup_view) fn run() {
    let cwd = std::env::current_dir().unwrap();
    assert_eq!(cwd.file_name().unwrap(), "run");
    let root = cwd.parent().unwrap();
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
            intent.owner_generation().into(),
        )
        .unwrap(),
    );
    let oracle = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-saved-reply-window.mjs");
    let seed = Command::new("node")
        .arg(oracle)
        .arg("emit-prediction")
        .arg(root)
        .output()
        .unwrap();
    assert!(
        seed.status.success(),
        "{}",
        String::from_utf8_lossy(&seed.stderr)
    );
    let ids: Value = serde_json::from_slice(&seed.stdout).unwrap();
    let selected = Selection {
        project_id: ids["project"].as_str().unwrap().into(),
        task_id: Some(ids["task"].as_str().unwrap().into()),
    };
    let prefs = SavedAppearance::read(profile.clone()).unwrap();
    let mut next = prefs.value.clone();
    next.show_predictions = true;
    next.muse_predictions = true;
    prefs.save(&next).unwrap();
    let WorkspaceStart::Saved(saved) = WorkspaceStart::prepare(
        OrdinaryProfileMode::Existing,
        profile,
        payload,
        intent.owner_generation().into(),
    )
    .unwrap();
    VerifiedMuseExecutable::with_private_window_saved_turn(|image, selection, _| {
        let selection = selection.to_owned();
        let owner = selected.clone();
        let mut stage = 0;
        let until = Instant::now() + Duration::from_secs(65);
        run_window(
            saved,
            cwd.clone(),
            move |v, w, cx| {
                assert_eq!(
                    v.selected.as_ref().map(|s| &s.task_id),
                    Some(&owner.task_id)
                );
                v.local_cli.owner = Some(owner.clone());
                v.local_cli.selection = selection.clone();
                v.connect_restricted_image(
                    owner,
                    image,
                    MuseImagePicker::private_window_lifetime(&selection, w),
                    cx,
                );
            },
            move |v, w, cx| {
                if Instant::now() >= until {
                    return Err(format!(
                        "Stage {stage} timed out. Connection: {}. Status: {}. History rows: {}.",
                        v.local_cli.notice,
                        v.status,
                        v.messages.len()
                    ));
                }
                match stage {
                    0 if v.local_cli.queue_connection().is_some()
                        && v.composer.focus_input(cx).is_some() =>
                    {
                        v.composer.focus_input(cx).unwrap().focus(w, cx);
                        write_new(&cwd.join("action-0.json"), &json!({"key":"Tab"}));
                        stage += 1;
                    }
                    1 if cwd.join("invoked-0.json").is_file() && v.composer.needs_review(w, cx) => {
                        write_new(&cwd.join("action-1.json"), &json!({"label":"Save draft"}));
                        stage += 1;
                    }
                    2 if cwd.join("invoked-1.json").is_file()
                        && !v.composer.saving()
                        && !v.composer.needs_review(w, cx) =>
                    {
                        write_new(
                            &cwd.join("observed.json"),
                            &json!({"task":selected.task_id,"project":selected.project_id,"actions":2}),
                        );
                        stage += 1;
                    }
                    3 => return Ok(v.allow_native_close(w, cx)),
                    _ => {}
                }
                Ok(false)
            },
        );
    });
}
