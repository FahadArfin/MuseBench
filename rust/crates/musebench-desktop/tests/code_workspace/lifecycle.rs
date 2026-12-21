//! Direct rustc harness also runs these production lifecycle decisions without GPUI.

use super::{CodeTab, LeafDrain, WorkspaceLifecycle};
use std::cell::Cell;

fn clean(tab: CodeTab) -> LeafDrain {
    LeafDrain {
        owner_id: tab.owner().into(),
        persisted: true,
        dirty: false,
        busy: false,
        confirmed: true,
        unknown: false,
    }
}
fn workspace() -> WorkspaceLifecycle<String> {
    let mut workspace = WorkspaceLifecycle::new("window-1");
    workspace
        .select_with(CodeTab::Projects, || Ok("project form".into()))
        .unwrap();
    workspace
        .select_with(CodeTab::Chat, || Ok("draft 日本語 🪐".into()))
        .unwrap();
    workspace
}

#[test]
fn revisiting_tabs_preserves_the_actual_retained_owner_and_dirty_form() {
    // Reconstructing a visited tab would lose this user's unsaved content.
    let mut workspace = workspace();
    workspace
        .retained
        .get_mut(&CodeTab::Chat)
        .unwrap()
        .push_str(" unsaved");
    let constructions = Cell::new(0);
    workspace
        .select_with(CodeTab::Projects, || {
            constructions.set(constructions.get() + 1);
            Ok("replacement".into())
        })
        .unwrap();
    workspace
        .select_with(CodeTab::Chat, || {
            constructions.set(constructions.get() + 1);
            Ok("replacement".into())
        })
        .unwrap();
    assert_eq!(constructions.get(), 0);
    assert_eq!(workspace.selected, CodeTab::Chat);
    assert_eq!(
        workspace.retained[&CodeTab::Chat],
        "draft 日本語 🪐 unsaved"
    );
}

#[test]
fn begin_fences_switching_and_new_owner_construction_before_any_leaf_call() {
    // Allowing tab admission after Begin omits that real owner from the close.
    let mut workspace = workspace();
    assert!(workspace.begin("window-1", "close-1"));
    let constructed = Cell::new(false);
    assert!(workspace
        .select_with(CodeTab::Review, || {
            constructed.set(true);
            Ok("review".into())
        })
        .is_err());
    assert!(!constructed.get());
    assert!(workspace
        .select_with(CodeTab::Projects, || unreachable!())
        .is_err());
    assert_eq!(workspace.selected, CodeTab::Chat);
    assert_eq!(workspace.retained.len(), 2);
    assert!(!workspace.begin("window-1", "close-2"));
}

#[test]
fn failed_lazy_constructor_keeps_the_previous_tab_and_admitted_owners() {
    let mut workspace = workspace();
    assert!(workspace
        .select_with(CodeTab::Review, || Err("unavailable"))
        .is_err());
    assert_eq!(workspace.selected, CodeTab::Chat);
    assert_eq!(workspace.retained.len(), 2);
}

#[test]
fn stale_generation_request_duplicate_and_unadmitted_receipts_cannot_complete_close() {
    // An unrelated or repeated response must never fill a missing owner's slot.
    let mut workspace = workspace();
    assert!(!workspace.begin("other-window", "close-1"));
    assert!(workspace.begin("window-1", "close-1"));
    assert!(!workspace.record(
        "other-window",
        "close-1",
        CodeTab::Projects,
        clean(CodeTab::Projects)
    ));
    assert!(!workspace.record(
        "window-1",
        "old-close",
        CodeTab::Projects,
        clean(CodeTab::Projects)
    ));
    assert!(!workspace.record(
        "window-1",
        "close-1",
        CodeTab::Review,
        clean(CodeTab::Review)
    ));
    assert!(workspace.record(
        "window-1",
        "close-1",
        CodeTab::Projects,
        clean(CodeTab::Projects)
    ));
    assert!(!workspace.record(
        "window-1",
        "close-1",
        CodeTab::Projects,
        clean(CodeTab::Projects)
    ));
    assert!(workspace.aggregate().is_none());
    assert!(!workspace.can_resume("close-1"));
}

#[test]
fn mismatched_owner_never_becomes_confirmed_even_after_later_expected_receipts() {
    let mut workspace = workspace();
    workspace.begin("window-1", "close-1");
    assert!(!workspace.record(
        "window-1",
        "close-1",
        CodeTab::Projects,
        clean(CodeTab::Chat)
    ));
    assert!(workspace.aggregate().is_none());
    workspace.record(
        "window-1",
        "close-1",
        CodeTab::Projects,
        clean(CodeTab::Projects),
    );
    workspace.record("window-1", "close-1", CodeTab::Chat, clean(CodeTab::Chat));
    let aggregate = workspace.aggregate().unwrap();
    assert!(!aggregate.confirmed);
    assert!(aggregate.unknown);
    assert!(!aggregate.persisted);
    assert!(!workspace.can_resume("close-1"));
}

#[test]
fn pending_receipt_is_not_terminal_and_unknown_receipt_stays_blocked() {
    let mut workspace = workspace();
    workspace.begin("window-1", "close-1");
    let mut pending = clean(CodeTab::Projects);
    pending.busy = true;
    assert!(!workspace.record("window-1", "close-1", CodeTab::Projects, pending));
    workspace.record("window-1", "close-1", CodeTab::Chat, clean(CodeTab::Chat));
    assert!(workspace.aggregate().is_none());
    assert!(!workspace.can_resume("close-1"));
    let mut unknown = clean(CodeTab::Projects);
    unknown.unknown = true;
    unknown.confirmed = false;
    unknown.persisted = false;
    assert!(workspace.record("window-1", "close-1", CodeTab::Projects, unknown));
    assert!(workspace.aggregate().unwrap().unknown);
    assert!(!workspace.can_resume("close-1"));
    assert!(!workspace.resume_with("close-1", |_, _| panic!("unknown must stay fenced")));
    assert!(!workspace.record(
        "window-1",
        "close-1",
        CodeTab::Projects,
        clean(CodeTab::Projects)
    ));
    assert!(workspace.aggregate().unwrap().unknown);
}

#[test]
fn clean_close_aggregates_only_after_every_exact_retained_owner_settles() {
    let mut workspace = workspace();
    workspace.begin("window-1", "close-1");
    workspace.record(
        "window-1",
        "close-1",
        CodeTab::Projects,
        clean(CodeTab::Projects),
    );
    assert!(workspace.aggregate().is_none());
    workspace.record("window-1", "close-1", CodeTab::Chat, clean(CodeTab::Chat));
    let aggregate = workspace.aggregate().unwrap();
    assert_eq!(aggregate.owner_id, "code-workspace");
    assert!(aggregate.persisted);
    assert!(aggregate.confirmed);
    assert!(!aggregate.dirty);
    assert!(!aggregate.busy);
    assert!(!aggregate.unknown);
}

#[test]
fn exact_cancel_retains_dirty_owners_and_never_resumes_an_unknown_or_missing_owner() {
    let mut workspace = workspace();
    workspace.begin("window-1", "close-1");
    let mut dirty = clean(CodeTab::Chat);
    dirty.dirty = true;
    dirty.persisted = false;
    workspace.record("window-1", "close-1", CodeTab::Chat, dirty);
    assert!(!workspace.resume_with("close-1", |_, _| panic!("missing owner")));
    workspace.record(
        "window-1",
        "close-1",
        CodeTab::Projects,
        clean(CodeTab::Projects),
    );
    assert!(workspace.aggregate().unwrap().dirty);
    assert!(!workspace.aggregate().unwrap().persisted);
    assert!(!workspace.resume_with("other-close", |_, _| panic!("wrong close")));
    assert!(workspace.resume_with("close-1", |_, _| true));
    assert_eq!(workspace.retained[&CodeTab::Chat], "draft 日本語 🪐");
    assert_eq!(workspace.selected, CodeTab::Chat);
    assert!(workspace.closing.is_none());
    assert!(!workspace.resume_with("close-1", |_, _| panic!("already resumed")));
    assert!(!workspace.begin("window-1", "close-1"));
    assert!(workspace.begin("window-1", "close-2"));
}

#[test]
fn failed_resume_keeps_global_fence_and_retries_only_unresumed_retained_owners() {
    let mut workspace = workspace();
    workspace.begin("window-1", "close-1");
    workspace.record(
        "window-1",
        "close-1",
        CodeTab::Projects,
        clean(CodeTab::Projects),
    );
    workspace.record("window-1", "close-1", CodeTab::Chat, clean(CodeTab::Chat));
    let mut calls = Vec::new();
    assert!(!workspace.resume_with("close-1", |tab, _| {
        calls.push(tab);
        tab != CodeTab::Chat
    }));
    assert_eq!(calls, vec![CodeTab::Projects, CodeTab::Chat]);
    assert!(workspace
        .select_with(CodeTab::Review, || panic!("fenced"))
        .is_err());
    calls.clear();
    assert!(workspace.resume_with("close-1", |tab, _| {
        calls.push(tab);
        true
    }));
    assert_eq!(calls, vec![CodeTab::Chat]);
    assert_eq!(workspace.retained.len(), 2);
}
