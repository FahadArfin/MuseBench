#[test]
fn chat_leases_share_one_real_slot_and_release_only_after_last_permit() {
    use super::super::closed_code_composer::chat_leases::{ChatLease, legacy_slot};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("chat-leases").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let same = OrdinarySourceRoots::prepare(profile).unwrap();
    let (_, projects) = roots.work_rehome_paths().unwrap();
    let base = Path::new(&projects);
    for name in ["one", "two", "three", "four", "five"] {
        fs::create_dir(base.join(name)).unwrap();
    }
    fs::create_dir(base.join("one").join("nested")).unwrap();
    let workspace = |name: &str| {
        Arc::new(
            roots
                .model_workspace(base.join(name).to_str().unwrap())
                .unwrap(),
        )
    };
    let one = ChatLease::acquire(&roots, workspace("one"), "project-one", "task-one").unwrap();
    assert!(one.current());
    assert!(one.matches(&same, "project-one", "task-one"));
    assert!(!one.matches(&same, "project-one", "other-task"));
    assert!(legacy_slot(&roots).is_err());
    assert!(ChatLease::acquire(&roots, workspace("one"), "alias", "task-other").is_err());
    assert!(ChatLease::acquire(&roots, workspace("one\\nested"), "nested", "task-nested").is_err());
    assert!(ChatLease::acquire(&roots, workspace("two"), "duplicate-task", "task-one").is_err());
    assert!(ChatLease::acquire(&roots, workspace("two"), "project-one", "another-task").is_err());
    let two = ChatLease::acquire(&same, workspace("two"), "project-two", "task-two").unwrap();
    let three =
        ChatLease::acquire(&roots, workspace("three"), "project-three", "task-three").unwrap();
    let four = ChatLease::acquire(&roots, workspace("four"), "project-four", "task-four").unwrap();
    assert!(one.same_group(&two));
    assert_eq!(one.active().unwrap().len(), 4);
    assert!(ChatLease::acquire(&roots, workspace("five"), "project-five", "task-five").is_err());
    let weak = one.downgrade();
    let clone = one.clone();
    drop(one);
    assert!(weak.upgrade().is_some());
    drop(clone);
    assert!(weak.upgrade().is_none());
    assert!(legacy_slot(&roots).is_err());
    drop(two);
    drop(three);
    drop(four);
    assert!(weak.upgrade().is_none());
    let legacy = legacy_slot(&roots).unwrap();
    assert!(ChatLease::acquire(&roots, workspace("five"), "project-five", "task-five").is_err());
    drop(legacy);
    assert!(ChatLease::acquire(&roots, workspace("five"), "project-five", "task-five").is_ok());

    let other_profile = Arc::new(fixture.create("chat-leases-other").unwrap());
    let other = OrdinarySourceRoots::prepare(other_profile).unwrap();
    assert!(!ChatLease::acquire(&other, workspace("two"), "other-project", "other-task").is_ok());
}
