#[test]
fn saved_desktop_assist_names_end_at_unicode_boundaries_and_revoke_by_identity() {
    use crate::ordinary_profile::SavedDesktopAssist;
    use serde_json::json;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("desktop-assist-unicode").unwrap());
    OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let source = fixture.root.join("desktop-assist-unicode/source-data/desktop-assist.json");
    let long_name = format!("{}😀tail", "a".repeat(199));
    let retained_name = format!("{}😀", "b".repeat(198));
    let policy = json!({"version":1,"enabled":true,"apps":[
        {"id":"1".repeat(64),"name":long_name,"path":r"C:\first.exe"},
        {"id":"2".repeat(64),"name":retained_name.clone(),"path":r"C:\second.exe"}
    ]});
    fs::write(&source, serde_json::to_vec(&policy).unwrap()).unwrap();
    let saved = SavedDesktopAssist::read(profile.clone()).unwrap();
    assert_eq!(saved.apps()[0].name, "a".repeat(199));
    assert_eq!(saved.apps()[1].name, retained_name);
    let remaining = saved.revoke(0).unwrap();
    assert_eq!(remaining.apps().len(), 1);
    assert_eq!(remaining.apps()[0].name, retained_name);
    let disk: serde_json::Value = serde_json::from_slice(&fs::read(source).unwrap()).unwrap();
    assert_eq!(disk["apps"][0]["name"].as_str(), Some(retained_name.as_str()));
}

#[test]
fn desktop_assist_retained_policy_revokes_only_the_reviewed_app_and_original_reopens() {
    use crate::ordinary_profile::{AppearanceError, SavedDesktopAssist};
    use serde_json::{Value, json};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("desktop-assist-policy").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let directory = fixture.root.join("desktop-assist-policy/source-data");
    let dos = OpenOptions::new()
        .read(true)
        .custom_flags(0x0200_0000)
        .open(&directory)
        .unwrap();
    assert_eq!(
        file_identity(&dos).unwrap(),
        roots.handles.directories[0].facts.identity
    );
    drop(dos);
    let source = directory.join("desktop-assist.json");
    let original = |operation: &str| -> Value {
        let r = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["test/fixtures/native-desktop-assist-policy.mjs", operation])
            .arg(&directory)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        serde_json::from_slice(&r.stdout).unwrap()
    };
    let empty = SavedDesktopAssist::read(profile.clone()).unwrap();
    assert!(empty.enabled && empty.apps().is_empty() && !source.exists());
    let before = original("seed");
    let stale = SavedDesktopAssist::read(profile.clone()).unwrap();
    let panel = SavedDesktopAssist::read(profile.clone()).unwrap();
    assert_eq!(panel.apps().len(), 2);
    assert_eq!(panel.apps()[0].name, panel.apps()[1].name);
    assert_eq!(
        panel.apps()[1].path,
        before["allowedApps"][1]["path"].as_str().unwrap()
    );
    assert!(matches!(empty.disable(), Err(AppearanceError::Conflict)));
    let retained = panel.revoke(0).unwrap();
    assert!(retained.enabled);
    assert!(matches!(stale.revoke(1), Err(AppearanceError::Conflict)));
    assert_eq!(
        original("read")["allowedApps"],
        json!([before["allowedApps"][1]])
    );
    let disabled = retained.disable().unwrap();
    assert!(!disabled.enabled);
    let after = original("read");
    assert_eq!(after["enabled"], false);
    assert_eq!(after["available"], false);
    assert_eq!(after["allowedApps"], json!([before["allowedApps"][1]]));
    let original_bytes = fs::read(&source).unwrap();
    fs::write(&source, b"{\"version\":2,\"apps\":[]}").unwrap();
    assert!(matches!(
        SavedDesktopAssist::read(profile.clone()),
        Err(AppearanceError::Invalid)
    ));
    drop(disabled);
    drop(roots);
    drop(profile);
    let external = directory.join("unrelated-policy.json");
    fs::write(&external, &original_bytes).unwrap();
    fs::remove_file(&source).unwrap();
    fs::hard_link(&external, &source).unwrap();
    let reopened = Arc::new(
        reopen_inner(
            &fixture.root.join("desktop-assist-policy"),
            PolicySource::Test(fixture.local.clone(), fixture.roaming.clone()),
        )
        .unwrap(),
    );
    assert!(SavedDesktopAssist::read(reopened).is_err());
    assert_eq!(fs::read(external).unwrap(), original_bytes);
}
