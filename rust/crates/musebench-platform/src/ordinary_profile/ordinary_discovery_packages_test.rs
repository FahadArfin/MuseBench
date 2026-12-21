#[test]
fn discovery_packages_retain_inventory_and_tree_until_publication() {
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let roots = OrdinarySourceRoots::prepare(Arc::new(fixture.create("source-plugins").unwrap())).unwrap();
    let plugins = roots.cli_profile().join(".local/share/muse/plugins");
    let package = plugins.join("cache/docs");
    let manifest = package.join(".muse-plugin/plugin.json");
    let inventory = plugins.join("installed.json");
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    std::fs::write(&manifest, b"{\"capabilities\":{}}").unwrap();
    std::fs::write(&inventory, br#"{"plugins":{"demo":{"enabled":true,"cache_path":"plugins/cache/docs"}}}"#).unwrap();
    let deadline = || Instant::now() + Duration::from_secs(5);
    let (value, lease) = roots.discovery_packages(deadline()).unwrap();
    let records = value["packages"]["plugins/cache/docs"].as_array().unwrap();
    assert_eq!(records.len(),2);
    assert_eq!(records[1]["name"],".muse-plugin/plugin.json");
    assert!(std::fs::write(&inventory, b"changed").is_err());
    assert!(std::fs::write(&manifest, b"changed").is_err());
    assert!(std::fs::rename(&package, plugins.join("cache/replaced")).is_err());
    lease.verify(deadline()).unwrap();
    if std::fs::write(package.join("new.txt"),b"added").is_ok() {
        assert!(lease.verify(deadline()).is_err());
    }
    drop(lease);
    let duplicate = package.join("duplicate-link");
    std::fs::hard_link(&manifest, &duplicate).unwrap();
    assert!(roots.discovery_packages(deadline()).is_err());
    std::fs::remove_file(duplicate).unwrap();
    std::fs::write(&inventory, br#"{"plugins":{"demo":{"enabled":false,"cache_path":"plugins/cache/../../outside"}}}"#).unwrap();
    assert!(roots.discovery_packages(deadline()).is_err());
}
