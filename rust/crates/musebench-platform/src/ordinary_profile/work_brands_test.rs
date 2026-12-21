#[test]
fn saved_work_brands_read_only_the_original_regular_file() {
    use musebench_core::work::brands::BrandBrowse;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("saved-brands").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let directory = roots.data_dir().join("work/studio/brands");
    let mut browse = BrandBrowse::default();
    let read = browse
        .admit(&serde_json::json!({"operation":"brands"}))
        .unwrap();
    let empty = browse
        .page(read, roots.brand_snapshot().unwrap(), || None)
        .unwrap();
    assert!(empty.items.is_empty());
    assert!(!directory.exists());
    fs::create_dir_all(&directory).unwrap();
    let slot = directory.join("brand-kits.json");
    fs::write(
        &slot,
        br##"{"version":1,"kits":[{"id":"one","name":"Original","colors":["#336699"]}]}"##,
    )
    .unwrap();
    let read = browse
        .admit(&serde_json::json!({"operation":"brands"}))
        .unwrap();
    let page = browse
        .page(read, roots.brand_snapshot().unwrap(), || None)
        .unwrap();
    assert_eq!(page.items[0].colors, ["#336699"]);
    let alias = directory.join("alias");
    fs::hard_link(&slot, &alias).unwrap();
    assert!(roots.brand_snapshot().is_err());
    fs::remove_file(alias).unwrap();
    fs::write(&slot, vec![b' '; 2 * 1024 * 1024 + 1]).unwrap();
    assert!(roots.brand_snapshot().is_err());
}
