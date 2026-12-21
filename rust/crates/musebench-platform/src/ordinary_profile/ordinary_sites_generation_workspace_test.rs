#[test]
fn sites_generation_workspace_stage_collect_cleanup() {
    use ordinary_sites_owner::OrdinarySitesGenerationWorkspace;
    use std::{collections::BTreeMap, time::Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("sites-generation").unwrap());
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let admits = |path: &str, directory: bool| {
        if directory { path == "assets" } else { matches!(path, "index.html" | "assets/style.css") }
    };
    let original = vec![
        ("index.html".into(), b"<h1>Original</h1>".to_vec()),
        ("assets/style.css".into(), b"body { color: black; }".to_vec()),
    ];
    let item = "12345678-1234-4321-8123-123456789abc";
    let workspace = OrdinarySitesGenerationWorkspace::stage(profile.clone(), item, &original, deadline, admits).unwrap();
    let directory = workspace.directory().unwrap();
    assert_eq!(std::fs::read(directory.join("public/index.html")).unwrap(), original[0].1);
    assert!(std::fs::write(directory.join("package.json"), b"{}").is_err());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(directory.join("package.json")).unwrap()).unwrap(),
        serde_json::json!({"name":format!("musebench-site-{item}"),"private":true,"scripts":{}})
    );
    std::fs::write(directory.join("public/index.html"), b"<h1>Generated</h1>").unwrap();
    let mut expected = original.clone();
    expected[0].1 = b"<h1>Generated</h1>".to_vec();
    let by_path = |files: Vec<(String,Vec<u8>)>| files.into_iter().collect::<BTreeMap<_,_>>();
    assert_eq!(by_path(workspace.collect(deadline, admits).unwrap()), by_path(expected));
    std::fs::write(directory.join("unapproved.txt"), b"outside public").unwrap();
    assert!(workspace.collect(deadline, admits).is_err());
    std::fs::remove_file(directory.join("unapproved.txt")).unwrap();

    // A second generation cannot mutate or reuse the first generation's root.
    let another = OrdinarySitesGenerationWorkspace::stage(profile.clone(), item, &original, deadline, admits).unwrap();
    let another_directory = another.directory().unwrap();
    assert_ne!(directory, another_directory);
    assert_eq!(by_path(another.collect(deadline, admits).unwrap()), by_path(original));
    another.cleanup(deadline, admits).unwrap();
    assert!(!another_directory.exists());
    workspace.cleanup(deadline, admits).unwrap();
    assert!(!directory.exists());
    profile.revalidate().unwrap();
}
