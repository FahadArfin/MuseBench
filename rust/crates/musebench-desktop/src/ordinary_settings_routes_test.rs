use super::*;

#[::core::prelude::v1::test]
fn native_settings_categories_match_original_names_and_restore_catalog_origin() {
    // Snapshot from ec5dd1a6284b9e8ed2ce01437685eb49c8ecef62, the final
    // pre-migration settings-catalog.mjs and native-control.mjs. The native
    // workspace can run this parity check without the archived Electron tree.
    let oracle: serde_json::Value =
        serde_json::from_str(include_str!("ordinary_settings_catalog_test.json")).unwrap();
    for category in CATEGORIES {
        let (id, label) = (category.id, category.label);
        assert_eq!(oracle["settings"][id]["label"], label);
        assert_eq!(oracle["settings"][id]["group"], category.group);
        assert_eq!(oracle["settings"][id]["keywords"], category.keywords);
        assert!(oracle["controls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|k| k == id));
        assert_eq!(
            catalog(id),
            oracle["catalog"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k == id)
        );
    }
    for row in oracle["searches"].as_array().unwrap() {
        let query = row[0].as_str().unwrap();
        let expected: Vec<_> = row[1]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|value| value.as_str())
            .filter(|id| CATEGORIES.iter().any(|category| category.id == *id))
            .collect();
        assert_eq!(
            search::matching(query)
                .map(|category| category.id)
                .collect::<Vec<_>>(),
            expected,
            "{query:?}"
        );
    }
    let mut routes = SettingsRoutes::default();
    routes.enter(Page::Category("control"), Page::Overview);
    let current = routes.page;
    routes.enter(Page::Customize("skills"), current);
    assert!(routes.previous == [Page::Category("control")]);
    routes.enter(Page::Customize("mcp"), Page::Customize("plugins"));
    assert!(routes.previous == [Page::Category("control")]);
    routes.enter(Page::Category("voice"), Page::Customize("mcp"));
    assert!(routes.previous == [Page::Category("control"), Page::Customize("mcp")]);
    routes.reset();
    assert!(matches!(routes.page, Page::Overview));
}

#[::core::prelude::v1::test]
fn settings_arrows_follow_visits_and_clear_abandoned_forward_pages() {
    let visit = |page| Visit { page, origin: Vec::new() };
    let mut history = PageHistory::default();
    let code = Page::Category("code");
    let voice = Page::Category("voice");
    history.record(visit(Page::Overview), code);
    history.record(visit(code), voice);
    assert!(history.target(false).unwrap().page == code);
    history.moved(false, visit(voice));
    assert!(history.target(true).unwrap().page == voice);
    history.moved(true, visit(code));
    assert!(history.target(true).is_none());
    history.moved(false, visit(voice));
    history.record(visit(code), code);
    assert!(history.target(true).is_some());
    history.record(visit(code), Page::Customize("skills"));
    assert!(history.target(true).is_none());
    assert!(history.target(false).unwrap().page == code);
}
