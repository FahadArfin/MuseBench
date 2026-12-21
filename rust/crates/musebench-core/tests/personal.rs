use musebench_core::personal::*;

#[test]
fn destinations_preserve_source_ids_services_and_official_targets() {
    for (id, target, service) in [
        ("bot", "https://muse.ai/", PersonalService::Muse),
        ("chat", "https://www.meta.ai/", PersonalService::Chat),
        ("ideas", "https://muse.ai/ideas", PersonalService::Muse),
        ("goals", "https://muse.ai/goals", PersonalService::Muse),
    ] {
        let destination = PersonalDestination::from_id(id).unwrap();
        assert_eq!(destination.id(), id);
        assert_eq!(destination.target(), target);
        assert_eq!(destination.service(), service);
    }
    for id in [
        "https://evil.example",
        "account",
        "work",
        "editor",
        "constructor",
    ] {
        assert!(PersonalDestination::from_id(id).is_none());
    }
}

#[test]
fn navigation_epoch_rejects_stale_completion_and_resets_history() {
    let mut state = PersonalViewState::new("view-1", 5, PersonalDestination::Bot).unwrap();
    let old = state
        .navigation_started(PersonalDestination::Ideas)
        .unwrap();
    let current = state
        .navigation_started(PersonalDestination::Goals)
        .unwrap();
    assert!(!state.navigation_finished(old, NavigationStatus::Ready, true, true));
    assert!(state.is_loading());
    assert!(!state.can_go_back());
    assert!(state.navigation_finished(current, NavigationStatus::Ready, true, false));
    assert!(!state.is_loading());
    assert!(state.can_go_back());
    assert!(!state.can_go_forward());
    assert_eq!(state.destination(), PersonalDestination::Goals);
}

#[test]
fn closed_view_and_wrong_generation_cannot_receive_late_updates() {
    let mut state = PersonalViewState::new("view-1", 5, PersonalDestination::Chat).unwrap();
    let ticket = state.navigation_started(PersonalDestination::Chat).unwrap();
    let mut other = PersonalViewState::new("view-1", 6, PersonalDestination::Chat).unwrap();
    other.navigation_started(PersonalDestination::Chat).unwrap();
    assert!(!other.navigation_finished(ticket.clone(), NavigationStatus::Failed, false, false));
    let mut different_view =
        PersonalViewState::new("view-2", 5, PersonalDestination::Chat).unwrap();
    different_view
        .navigation_started(PersonalDestination::Chat)
        .unwrap();
    assert!(!different_view.navigation_finished(
        ticket.clone(),
        NavigationStatus::Failed,
        false,
        false
    ));
    state.close();
    assert!(!state.navigation_finished(ticket, NavigationStatus::Ready, true, true));
    assert!(state.navigation_started(PersonalDestination::Bot).is_none());
}

#[test]
fn invalid_view_ids_do_not_enter_the_model() {
    for id in [
        "".to_string(),
        "x".repeat(129),
        "private\nvalue".to_string(),
    ] {
        assert!(PersonalViewState::new(&id, 1, PersonalDestination::Bot).is_none());
    }
}

#[test]
fn completion_is_one_shot_and_failed_navigation_does_not_enable_history() {
    let mut state = PersonalViewState::new("view-1", 5, PersonalDestination::Bot).unwrap();
    let ticket = state.navigation_started(PersonalDestination::Bot).unwrap();
    assert!(state.navigation_finished(ticket.clone(), NavigationStatus::Failed, true, true));
    assert!(!state.is_loading());
    assert!(!state.can_go_back());
    assert!(!state.can_go_forward());
    assert!(!state.navigation_finished(ticket, NavigationStatus::Ready, true, true));
}
