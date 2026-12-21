use super::*;

fn selection(index: usize) -> Selection {
    Selection {
        project_id: format!("project-{index}"),
        task_id: Some(format!("chat-{index}")),
    }
}
#[::core::prelude::v1::test]
fn disconnected_text_survives_park_and_restore_without_holding_a_process() {
    let owner = selection(0);
    let draft = Arc::new(disconnected_text::Draft::new(
        owner.clone(), disconnected_text::Origin::Followup, "unsaved".into(),
    ));
    let mut cli = LocalCli {
        owner: Some(owner.clone()),
        disconnect_draft: Some(draft.clone()),
        ..Default::default()
    };
    let mut registry = BackgroundChats::default();
    assert!(!cli.holds_process());
    registry.select(&mut cli, Some(&selection(1)), "first".into());
    assert!(cli.disconnect_draft.is_none());
    assert_eq!(registry.parked.len(), 1);
    registry.select(&mut cli, Some(&owner), "second".into());
    assert!(Arc::ptr_eq(cli.disconnect_draft.as_ref().unwrap(), &draft));
    assert!(registry.parked.is_empty());
}

fn running(owner: &Selection, cancel: &Arc<AtomicBool>) -> LocalCli {
    let mut cli = LocalCli {
        owner: Some(owner.clone()),
        running: true,
        ..Default::default()
    };
    cli.turn.track(cancel.clone());
    cli
}
#[core::prelude::v1::test]
fn parked_chat_progress_stop_and_restore_keep_exact_turn_owners() {
    let owners = (0..4).map(selection).collect::<Vec<_>>();
    let signals = (0..4)
        .map(|_| Arc::new(AtomicBool::new(false)))
        .collect::<Vec<_>>();
    let mut registry = BackgroundChats::default();
    let mut selected = LocalCli::default();
    for i in 0..4 {
        registry.select(&mut selected, Some(&owners[i]), String::new());
        selected = running(&owners[i], &signals[i]);
    }
    assert_eq!(registry.parked.len(), 3);
    for (i, owner) in owners.iter().enumerate() {
        let cli = registry.runtime_mut(&mut selected, owner).unwrap();
        assert!(cli.turn.matches(&signals[i]));
        assert!(!cli.turn.matches(&signals[(i + 1) % 4]));
        cli.notice = format!("Progress on {i}");
    }
    let target = &owners[1];
    let cli = registry.runtime_mut(&mut selected, target).unwrap();
    cli.turn
        .stop_signal()
        .unwrap()
        .store(true, Ordering::Release);
    assert_eq!(
        signals
            .iter()
            .map(|s| s.load(Ordering::Acquire))
            .collect::<Vec<_>>(),
        [false, true, false, false]
    );
    registry.select(&mut selected, Some(target), "Chat 3".into());
    assert_eq!(selected.notice, "Progress on 1");
    assert!(selected.turn.matches(&signals[1]));
    assert!(!selected.can_park()); // Synthetic turns intentionally lack an admitted navigation grant.
    let finished = registry.runtime_mut(&mut selected, &owners[0]).unwrap();
    finished.turn = Default::default();
    finished.running = false;
    finished.notice = "Completed A".into();
    assert_eq!(selected.notice, "Progress on 1");
    let another = Arc::new(AtomicBool::new(false));
    let finished = registry.runtime_mut(&mut selected, &owners[0]).unwrap();
    finished.turn.track(another.clone());
    assert!(finished.turn.matches(&another));
    assert!(!finished.turn.matches(&signals[0]));
    drop(registry);
    assert!(signals[2].load(Ordering::Acquire) && signals[3].load(Ordering::Acquire));
}

#[core::prelude::v1::test]
fn version_cleanup_unknown_survives_ownerless_and_parked_chat_swaps() {
    let first = selection(0);
    let second = selection(1);
    let cancel = Arc::new(AtomicBool::new(false));
    let mut registry = BackgroundChats::default();
    let mut selected = LocalCli::default();

    // Settings can run a version check even when no saved chat is selected.
    assert!(selected.owner.is_none());
    assert!(!registry.version_cleanup_unknown);
    registry.version_cleanup_unknown = true;
    registry.select(&mut selected, Some(&first), String::new());
    assert!(registry.version_cleanup_unknown);
    assert!(!selected.uncertain);

    // Replacing and restoring the chat-local runtime must not own or reset
    // the profile-wide fence, even if that runtime retains a separate turn.
    selected = running(&first, &cancel);
    registry.select(&mut selected, Some(&second), String::new());
    assert!(registry.version_cleanup_unknown);
    assert_eq!(registry.parked.len(), 1);
    registry.select(&mut selected, Some(&first), String::new());
    assert!(registry.version_cleanup_unknown);
    assert!(selected.turn.matches(&cancel));
    assert!(!selected.uncertain);

    // A newly opened registry starts with fresh in-memory state.
    assert!(!BackgroundChats::default().version_cleanup_unknown);
}

#[core::prelude::v1::test]
fn local_version_check_is_a_busy_nonparkable_transition() {
    let mut cli = LocalCli {
        owner: Some(selection(0)),
        checking_version: true,
        ..Default::default()
    };
    assert!(cli.transitioning());
    assert!(cli.busy());
    assert!(!cli.can_park());

    cli.checking_version = false;
    assert!(!cli.transitioning());
    assert!(!cli.busy());
    // This pure fixture has no admitted navigation proof, so even after the
    // version operation finishes it does not gain parking authority.
    assert!(!cli.can_park());
}
