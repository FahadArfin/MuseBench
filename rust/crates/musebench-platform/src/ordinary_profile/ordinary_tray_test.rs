#[test]
fn original_background_and_tray_reopen_preserve_unread_and_explicit_quit() {
    use crate::ordinary_profile::{SavedBackgroundPreference, SavedTraySnapshot};
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-background-tray").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let original = |action: &str| {
        let out = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-tray-background.mjs",
                action,
                &data,
                &projects,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let missing = SavedBackgroundPreference::read(profile.clone()).unwrap();
    assert!(!missing.enabled);
    // The original owner uses path-based rename. Release the native directory
    // leases before starting the original writer, as in a real handoff.
    drop(missing);
    drop(roots);
    drop(profile);
    let oracle: Value = serde_json::from_slice(&original("seed")).unwrap();
    let profile = Arc::new(
        reopen_inner(
            &fixture.root.join("native-background-tray"),
            PolicySource::Test(fixture.local.clone(), fixture.roaming.clone()),
        )
        .unwrap(),
    );
    let setting = SavedBackgroundPreference::read(profile.clone()).unwrap();
    assert!(setting.enabled);
    let until = || Instant::now() + Duration::from_secs(5);
    let menu = SavedTraySnapshot::read(profile.clone(), true, until()).unwrap();
    let mut wire = json!(menu.menu);
    assert_eq!(
        wire.as_object_mut().unwrap().remove("backgroundEnabled"),
        Some(json!(true))
    );
    assert_eq!(wire, oracle["menu"]);
    let task = oracle["task"].as_str().unwrap();
    assert_eq!(menu.project(task), oracle["project"].as_str());
    let ids = &menu.menu.unread[0].activity_ids;
    assert!(menu
        .mark_opened(profile.clone(), task, &["0".repeat(64)], &[], until())
        .is_err());
    menu.mark_opened(profile.clone(), task, ids, &[], until())
        .unwrap();
    assert!(SavedTraySnapshot::read(profile.clone(), true, until())
        .unwrap()
        .menu
        .unread
        .is_empty());
    assert!(!setting.save(false).unwrap().enabled);
    assert!(setting.save(true).is_err());
    drop(setting);
    drop(profile);
    original("verify");
    crate::ordinary_tray::check_private_visibility_and_retirement();
}
