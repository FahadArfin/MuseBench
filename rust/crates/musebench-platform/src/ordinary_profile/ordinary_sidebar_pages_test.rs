#[test]
fn saved_sidebars_page_original_order_and_reopen_the_selected_chat() {
    use super::super::closed_code_composer::OrdinarySavedNavigation;
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    for size in [101usize, 1000] {
        let profile = Arc::new(fixture.create(&format!("task-pages-{size}")).unwrap());
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let run = |script: &str, action: &str, ids: &[&str]| {
            let out = std::process::Command::new("node")
                .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
                .arg(format!("test/fixtures/{script}.mjs"))
                .args([action, &data, &projects])
                .args(ids)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            out.stdout
        };
        let ids: serde_json::Value =
            serde_json::from_slice(&run("native-cold-navigation", "seed", &[])).unwrap();
        let p = ids["projects"][1].as_str().unwrap();
        let last = ids["chats"][3].as_str().unwrap();
        let other = ids["chats"][2].as_str().unwrap();
        let count = size.to_string();
        let args = [p, last, other, &count];
        let expected: Vec<String> =
            serde_json::from_slice(&run("native-cold-sidebar-pages", "seed", &args)).unwrap();
        let until = || Instant::now() + Duration::from_secs(2);
        let cold = crate::process::OrdinaryWorker::open_bootstrap_sidebar(profile.clone(), until())
            .unwrap()
            .unwrap();
        assert_eq!(cold["active"]["taskId"], last);
        assert_eq!(cold["chatPage"]["start"], ((size - 1) / 100) * 100);
        assert_eq!(
            cold["tasks"].as_array().unwrap().last().unwrap()["id"],
            last
        );
        let revision = cold["chatPage"]["revision"].as_str().unwrap();
        let mut actual = Vec::new();
        for offset in (0..size).step_by(100) {
            let page = roots
                .read_bootstrap_task_page(p, None, offset, Some(revision), until())
                .unwrap()
                .unwrap();
            assert_eq!(page["chatPage"]["total"], size);
            assert_eq!(page["chatPage"]["start"], offset);
            assert!(page["tasks"].as_array().unwrap().len() <= 100);
            actual.extend(
                page["tasks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["id"].as_str().unwrap().to_owned()),
            );
        }
        assert_eq!(actual, expected);
        let previous_start=((size-1)/100-1)*100;
        let previous=roots.read_bootstrap_task_page(p,None,previous_start,Some(revision),until()).unwrap().unwrap();
        assert_eq!(previous["tasks"][0]["id"],expected[previous_start]);
        let anchored = roots
            .read_bootstrap_task_page(p, Some(other), 0, None, until())
            .unwrap()
            .unwrap();
        assert!(anchored["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == other));
        let skip = ids["projects"][0].as_str().unwrap();
        assert!(roots
            .read_bootstrap_task_page(skip, Some(other), 0, None, until())
            .is_err());
        run("native-cold-sidebar-pages", "reorder", &args);
        assert!(roots
            .read_bootstrap_task_page(p, None, 0, Some(revision), until())
            .is_err());
        OrdinarySavedNavigation::select(
            profile.clone(),
            Some(p),
            Some(last),
            p,
            Some(other),
            until(),
        )
        .unwrap();
        let cold = crate::process::OrdinaryWorker::open_bootstrap_sidebar(profile.clone(), until())
            .unwrap()
            .unwrap();
        assert_eq!(cold["active"]["taskId"], other);
        assert!(cold["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["id"] == other));
        run("native-cold-sidebar-pages", "reopen", &args);
    }
}

#[test]
fn sidebar_project_drag_persists_when_native_workspace_is_read_again() {
    use super::super::closed_code_composer::{OrdinarySavedNavigation as Nav, SavedSidebar, SidebarSection};
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("project-drag").unwrap());
    OrdinarySourceRoots::prepare(profile.clone()).unwrap().initialize_new_controller().unwrap();
    let deadline = || Instant::now() + Duration::from_secs(10);
    let first = Nav::create_project(profile.clone(), None, None, "Alpha", "", "", deadline()).unwrap();
    let active = Nav::create_project(profile.clone(), Some(&first), None, "Bravo", "", "", deadline()).unwrap();
    let section = SidebarSection::Projects;
    let catalog = Arc::new(SavedSidebar::read(profile.clone(), &active, None, deadline()).unwrap());
    let rows: Vec<_> = catalog.rows(&section).map(|(id, name, owner)|
        (id.to_owned(), owner.to_owned(), name.to_owned(), None)).collect();
    assert_eq!(rows.len(), 2);
    let endpoint = |i: usize| (rows[i].0.as_str(), rows[i].1.as_str(), rows[i].2.as_str(), None);
    let review = catalog.review_reorder(section.clone(), endpoint(1), endpoint(0), false, 0, Some(2), &rows).unwrap();
    review.apply(Some(&active), None, deadline()).unwrap();
    drop(review);
    drop(catalog);
    let fresh = SavedSidebar::read(profile, &active, None, deadline()).unwrap();
    assert_eq!(fresh.rows(&section).map(|(id, _, _)| id).collect::<Vec<_>>(),
        vec![rows[1].0.as_str(), rows[0].0.as_str()]);
}
