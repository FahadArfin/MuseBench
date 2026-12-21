use musebench_platform::background::{
    BackgroundService, CloseGate, DictationState, OwnerReceipt, TrayCommand,
};
use musebench_platform::services::NativeActionContext;

fn action(id: &str) -> NativeActionContext {
    NativeActionContext {
        generation: 1,
        window_id: "window".into(),
        action_id: id.into(),
    }
}

#[test]
fn tray_tickets_require_current_owner_window_and_one_use_action() {
    let mut service = BackgroundService::new(1, "background", "window").unwrap();
    let ticket = service
        .tray(&action("click"), "background", TrayCommand::NewChat)
        .unwrap();
    assert!(service
        .tray(&action("click"), "background", TrayCommand::Feedback)
        .is_none());
    assert!(!service.ack_tray(&action("wrong-owner"), "other", &ticket.id));
    assert!(!service.ack_tray(&action("wrong-ticket"), "background", "stale"));
    assert!(service.ack_tray(&action("ack"), "background", &ticket.id));
    assert!(!service.ack_tray(&action("duplicate"), "background", &ticket.id));
    service.destroy_window();
    assert!(service
        .tray(&action("dead"), "background", TrayCommand::Settings)
        .is_none());
}

#[test]
fn notification_disabled_and_microphone_denied_are_explicit() {
    let mut service = BackgroundService::new(1, "background", "window").unwrap();
    assert!(!service.notification_allowed(false));
    assert!(service.configure_notifications(&action("prefs"), "background", true, false));
    assert!(service.notification_allowed(false));
    assert!(!service.notification_allowed(true));
    assert!(service
        .start_dictation(&action("denied"), "background", false)
        .is_none());
    assert_eq!(service.dictation_state(), DictationState::Denied);
}

#[test]
fn late_dictation_completion_never_revives_stopped_or_destroyed_window() {
    let mut service = BackgroundService::new(1, "background", "window").unwrap();
    let ticket = service
        .start_dictation(&action("start"), "background", true)
        .unwrap();
    assert!(service.stop_dictation(&action("stop"), "background"));
    assert!(!service.complete_dictation(&ticket));
    assert!(service
        .start_dictation(&action("replacement"), "background", true)
        .is_none());
    assert!(service.confirm_dictation_stopped(&ticket));
    let next = service
        .start_dictation(&action("next"), "background", true)
        .unwrap();
    service.destroy_window();
    assert!(!service.complete_dictation(&next));
}

#[test]
fn all_domain_gate_needs_exact_owner_receipts_and_unknown_blocks_replacement() {
    let mut gate = CloseGate::new("host-1", ["chat", "editor", "export"]);
    assert!(gate.begin("host-1", "close-1"));
    assert!(gate.record("host-1", "close-1", OwnerReceipt::confirmed("chat")));
    assert!(gate.record("host-1", "close-1", OwnerReceipt::confirmed("editor")));
    assert!(!gate.can_close());
    assert!(!gate.record("host-1", "stale", OwnerReceipt::confirmed("export")));
    assert!(gate.record("host-1", "close-1", OwnerReceipt::unknown("export")));
    assert!(!gate.can_close());
    assert!(!gate.can_replace("export"));
    assert!(!gate.record("host-1", "close-1", OwnerReceipt::confirmed("export")));
    assert!(!gate.begin("host-1", "retry"));
}

#[test]
fn dirty_busy_and_cancelled_never_equal_confirmed_shutdown() {
    for kind in ["dirty", "busy"] {
        let mut gate = CloseGate::new("host-1", ["editor"]);
        gate.begin("host-1", "close");
        let mut receipt = OwnerReceipt::confirmed("editor");
        if kind == "dirty" {
            receipt.dirty = true;
            receipt.persisted = false;
        } else {
            receipt.busy = true;
        }
        gate.record("host-1", "close", receipt);
        assert!(!gate.can_close());
        assert!(!gate.can_replace("editor"));
    }
    let mut gate = CloseGate::new("host-1", ["editor"]);
    assert!(!gate.begin("old", "close"));
    gate.begin("host-1", "close");
    assert!(gate.cancel("close"));
    assert!(!gate.record("host-1", "close", OwnerReceipt::confirmed("editor")));
    assert!(!gate.can_close());
    assert!(!gate.can_replace("editor"));
}

#[test]
fn confirmed_all_domain_close_allows_replacement_only_after_every_receipt() {
    let mut gate = CloseGate::new("host-1", ["chat", "editor", "export"]);
    gate.begin("host-1", "close");
    for id in ["chat", "editor", "export"] {
        assert!(gate.record("host-1", "close", OwnerReceipt::confirmed(id)));
    }
    assert!(gate.can_close());
    assert!(gate.can_replace("editor"));
}

#[test]
fn notification_events_are_bounded_and_cannot_carry_arbitrary_content() {
    let mut service = BackgroundService::new(1, "background", "window").unwrap();
    assert!(service.notification("run", "chat", false).is_none());
    service.configure_notifications(&action("prefs"), "background", true, true);
    let event = service.notification("run", "chat", false).unwrap();
    assert_eq!(event.run_id, "run");
    assert_eq!(event.owner_id, "background");
    assert!(service
        .notification(&"r".repeat(201), "chat", false)
        .is_none());
    service.destroy_window();
    assert!(service.notification("run", "chat", false).is_none());
}

#[test]
fn malformed_or_empty_close_registries_cannot_approve_shutdown() {
    for owners in [vec![], vec!["chat", "chat"], vec!["bad owner"]] {
        let mut gate = CloseGate::new("host-1", owners);
        assert!(!gate.begin("host-1", "close"));
        assert!(!gate.can_close());
    }
}

#[test]
fn unknown_capture_cannot_be_cleared_by_a_late_receipt_or_replacement() {
    let mut service = BackgroundService::new(1, "background", "window").unwrap();
    let ticket = service
        .start_dictation(&action("start"), "background", true)
        .unwrap();
    assert!(service.dictation_shutdown_unknown(&ticket));
    assert!(!service.confirm_dictation_stopped(&ticket));
    assert!(!service.complete_dictation(&ticket));
    assert!(service
        .start_dictation(&action("replacement"), "background", true)
        .is_none());
    assert_eq!(service.dictation_state(), DictationState::Unknown);
}

#[test]
fn replacement_window_cannot_accept_an_old_windows_capture_receipt() {
    let mut old = BackgroundService::new(1, "background", "window").unwrap();
    let ticket = old
        .start_dictation(&action("start"), "background", true)
        .unwrap();
    old.destroy_window();
    let mut replacement = BackgroundService::new(1, "background", "replacement").unwrap();
    let mut context = action("start");
    context.window_id = "replacement".into();
    replacement
        .start_dictation(&context, "background", true)
        .unwrap();
    assert!(!replacement.confirm_dictation_stopped(&ticket));
}
