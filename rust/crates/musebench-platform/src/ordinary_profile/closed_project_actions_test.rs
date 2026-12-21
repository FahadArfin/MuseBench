#[test]
fn reviewed_project_actions_roundtrip_with_original_windows_controller() {
    use crate::ordinary_profile::{ProjectActionCommands, ProjectActionInput, SavedProjectActions};
    use serde_json::Value;
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("named-actions").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let node = |script: &str, args: &[&str]| {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg(script)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let initial = node(
        "test/fixtures/native-cold-navigation.mjs",
        &["seed", &data, &projects],
    );
    let project = initial["projects"][1].as_str().unwrap();
    let chat = initial["chats"][3].as_str().unwrap();
    let root = Path::new(&projects).join("deuxième");
    let until = || Instant::now() + Duration::from_secs(8);
    let inspect =
        || SavedProjectActions::inspect(profile.clone(), project, Some(chat), until()).unwrap();
    let empty = inspect();
    assert!(empty.actions().is_empty());
    assert!(!root.join(".musebench/actions.json").exists());
    let original = node(
        "test/fixtures/native-project-actions.mjs",
        &["seed", root.to_str().unwrap()],
    );
    let before = inspect();
    assert_eq!(original["revision"], before.revision());
    let mut change = before.actions()[0].definition.clone();
    assert!(empty.save(change.clone(), until()).is_err());
    let held = before.hold_action_folder("format", until()).unwrap();
    assert!(std::fs::rename(root.join("nested"), root.join("moved")).is_err());
    drop(held);
    change
        .commands
        .set("win32", "node updated.cjs".into())
        .unwrap();
    let second = before.save(change, until()).unwrap();
    assert!(before.verify(until()).is_err());
    let mut commands = ProjectActionCommands::default();
    commands.set("linux", "printf docs".into()).unwrap();
    let third = second
        .save(
            ProjectActionInput {
                id: "docs".into(),
                name: "Documentation".into(),
                cwd: ".".into(),
                commands,
                timeout_seconds: 120,
            },
            until(),
        )
        .unwrap();
    node(
        "test/fixtures/native-project-actions.mjs",
        &["check", root.to_str().unwrap(), third.revision()],
    );
    let mut bad = third.actions()[0].definition.clone();
    bad.cwd = "../elsewhere".into();
    assert!(third.save(bad, until()).is_err());
    std::fs::write(root.join(".musebench/actions.json"), b"{bad").unwrap();
    assert!(third.verify(until()).is_err());
    assert!(third
        .save(third.actions()[1].definition.clone(), until())
        .is_err());
    assert_eq!(
        std::fs::read(root.join(".musebench/actions.json")).unwrap(),
        b"{bad"
    );
}
