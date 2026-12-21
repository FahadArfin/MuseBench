include!("closed_work_conversion_test.rs");
include!("closed_work_legacy_conversion_test.rs");
include!("closed_work_templates_test.rs");
include!("closed_work_business_test.rs");
#[test]
fn portable_work_bundle_matches_original_bytes_and_historical_asset_scope() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    let f = Fixture::new();
    let root = f.root.join("cold-portable-project");
    let mut owner =
        OrdinaryWorkLibrary::open(Arc::new(f.create("cold-portable-project").unwrap())).unwrap();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-portable-project.mjs");
    let original = |action: &str| {
        let out = std::process::Command::new("node")
            .arg(&src)
            .arg(&root)
            .arg(action)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let seed = original("seed");
    let id = seed["id"].as_str().unwrap();
    owner.list("", None, None).unwrap();
    owner.document(id, 1, 0, 0).unwrap();
    for (name, historical) in [("head.musework", false), ("history.musework", true)] {
        let mut chosen = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(root.join(name))
            .unwrap();
        assert!(owner
            .fixture_export_package(id, 0, historical, &mut chosen)
            .is_err());
        assert_eq!(chosen.metadata().unwrap().len(), 0);
        let size = owner
            .fixture_export_package(id, 1, historical, &mut chosen)
            .unwrap();
        assert_eq!(chosen.metadata().unwrap().len(), size as u64);
    }
    println!("Portable Work originals: {}", original("verify"));
    let path = root.join("history.musework");
    let mut corrupt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let invalid_name = root.join("corrupt.musework");
    corrupt["assets"][0]["bytes"] = 999.into();
    std::fs::write(&invalid_name, serde_json::to_vec(&corrupt).unwrap()).unwrap();
    assert!(owner
        .fixture_import_portable(std::fs::File::open(&invalid_name).unwrap())
        .is_err());
    let (imported, title, kind) = owner
        .fixture_import_portable(std::fs::File::open(path).unwrap())
        .unwrap();
    assert_eq!(imported.revision, 1);
    owner.open_written(&imported, &title, &kind).unwrap();
    owner.list("", None, None).unwrap();
    owner.document(id, 1, 0, 0).unwrap();
    let (duplicate, title, kind) = owner
        .fixture_duplicate_project(id, 1, "Publication à partager copy")
        .unwrap();
    assert_ne!(duplicate.item_id, imported.item_id);
    assert_eq!(duplicate.revision, 0);
    owner.open_written(&duplicate, &title, &kind).unwrap();
    drop(owner);
    println!(
        "Original imported and duplicated projects: {}",
        original("verify-import")
    );
}
