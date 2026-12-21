#[test]
fn native_tutorial_review_to_checkpoint() {
    use super::super::closed_code_composer::{
        OrdinaryCheckpointReview as Checkpoints, OrdinarySavedNavigation as Nav, SavedPlanChange,
        SavedPreviewSnapshot as Preview, SavedTaskPlan,
    };
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};
    let d = || Instant::now() + Duration::from_secs(15);
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("tea").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    roots.initialize_new_controller().unwrap();
    let project =
        Nav::create_demo(profile.clone(), None, None, d()).expect("create a scoped project");
    let sidebar = roots.read_bootstrap_sidebar(d()).unwrap().unwrap();
    assert_eq!(sidebar["active"]["projectId"], project);
    let task = sidebar["active"]["taskId"]
        .as_str()
        .expect("selected tutorial chat");
    let inspect = || Preview::inspect(profile.clone(), &project, task, d()).unwrap();
    let unedited = inspect();
    assert_eq!(unedited.tutorial_filter_enabled(), Some(false));
    assert!(unedited.acceptance_block.is_some());
    assert!(Nav::apply_demo(profile.clone(), &project, task, d()).is_err());
    let check = || Nav::tutorial_check(profile.clone(), &project, task, d()).unwrap();
    assert_eq!(check().status, "failed");
    let plan = SavedTaskPlan::read(profile.clone(), &project, task, d()).unwrap();
    assert!(plan.can_approve());
    let approved = plan.apply(SavedPlanChange::Approve, d()).unwrap();
    assert!(approved.approved());
    let apply = || Nav::apply_demo(profile.clone(), &project, task, d()).unwrap();
    let edited = apply();
    assert_ne!(edited, unedited.revision);
    assert_eq!(apply(), edited);
    assert_eq!(check().status, "passed");
    let preview = inspect();
    assert_eq!(preview.tutorial_filter_enabled(), Some(true));
    assert_eq!(preview.acceptance_block, None);
    assert_eq!(preview.html_paths(), vec!["index.html"]);
    // Stand in for the webview's signal to test the transaction only. The
    // real navigation witness is exercised separately on the Windows desktop.
    let closed = AtomicBool::new(false);
    let open = Arc::new(AtomicBool::new(true));
    assert!(preview.accept("index.html", &closed, d()).is_err());
    assert!(preview.accept("../index.html", &open, d()).is_err());
    assert!(unedited.accept("index.html", &open, d()).is_err());
    assert!(preview.accept("index.html", &open, d()).is_err());
    preview.mark_inspected("index.html", &open, d()).unwrap();
    assert!(!preview.is_inspected("index.html", &AtomicBool::new(true)));
    assert!(preview.is_inspected("index.html", &open));
    let id = preview.accept("index.html", &open, d()).unwrap();
    assert!(preview.accept("index.html", &open, d()).is_err());
    let saved = Checkpoints::list(profile.clone(), &project, task, d()).unwrap();
    assert_eq!(saved.checkpoints.len(), 1);
    assert_eq!(saved.checkpoints[0].id, id);
    let read = Checkpoints::load(profile.clone(), &project, task, &id, d()).unwrap();
    assert!(read.paths.is_empty());
    assert_eq!(read.revision, edited);
    assert!(inspect().acceptance_block.is_some());
}
