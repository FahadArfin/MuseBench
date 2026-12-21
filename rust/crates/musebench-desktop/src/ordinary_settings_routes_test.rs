use super::*;

#[::core::prelude::v1::test]
fn native_settings_categories_match_original_names_and_restore_catalog_origin() {
    let original = std::process::Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["--input-type=module", "-e", r#"import {SETTINGS_CATEGORIES,findSettings} from './src/ui/settings-catalog.mjs';
        import {NATIVE_SETTINGS,NATIVE_CUSTOMIZE} from './src/shared/native-control.mjs';
        const queries=['','\uFEFF','THEME font','approval access','mcp','microphone','charterxyz','cusTOmize tools','export \t history','mcp\u0085tools'];
        console.log(JSON.stringify({settings:Object.fromEntries(SETTINGS_CATEGORIES.map(r=>[r.id,r])),
          searches:queries.map(q=>[q,findSettings(q).map(r=>r.id)]),controls:NATIVE_SETTINGS,catalog:NATIVE_CUSTOMIZE}));"#])
        .output().unwrap();
    assert!(
        original.status.success(),
        "{}",
        String::from_utf8_lossy(&original.stderr)
    );
    let oracle: serde_json::Value = serde_json::from_slice(&original.stdout).unwrap();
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
