// Policy/projection tests; these do not claim Windows UIA or physical focus acceptance.
use musebench_platform::{accessibility, services};
#[allow(dead_code)]
#[path = "../src/capture_windows.rs"]
mod capture_windows;
#[allow(dead_code)]
#[path = "../src/app_control.rs"]
mod app_control;
#[path = "../src/accessibility.rs"]
mod mapping;
use accessibility::*;
use services::NativeActionContext;

fn node(id: &str, role: AccessibilityRole) -> AccessibilityNode {
    AccessibilityNode {
        id: id.into(),
        parent_id: None,
        role,
        label: format!("Label {id}"),
        enabled: true,
        selected: false,
        focusable: true,
        bounds: ObservedBounds {
            x: 10.,
            y: 20.,
            width: 100.,
            height: 30.,
        },
    }
}
fn publisher() -> AccessibilityPublisher {
    AccessibilityPublisher::new(7, "window-7".into()).unwrap()
}
fn action(id: &str, revision: u64, action: AccessibilityAction) -> AccessibilityActionRequest {
    AccessibilityActionRequest {
        context: NativeActionContext {
            generation: 7,
            window_id: "window-7".into(),
            action_id: "uia-1".into(),
        },
        revision,
        control_id: id.into(),
        action,
    }
}

#[test]
fn control_ids_survive_relayout() {
    let mut p = publisher();
    let n = node("code", AccessibilityRole::Button);
    p.publish_semantic_tree(7, 1, vec![n.clone()], FocusOwner::None)
        .unwrap();
    let mut moved = n.clone();
    moved.bounds.x = 250.;
    moved.bounds.width = 200.;
    let receipt = p
        .publish_semantic_tree(7, 2, vec![moved], FocusOwner::None)
        .unwrap();
    assert_eq!(p.nodes()[0].id, n.id);
    assert_eq!(p.nodes()[0].bounds.x, 250.);
    assert_eq!(receipt.revision, 2);
    assert_eq!(receipt.provider, "gpui-accesskit");
    assert!(!receipt.os_verified);
    assert_eq!(
        p.admit(&action("code", 1, AccessibilityAction::Invoke)),
        Err(AccessibilityError::StaleRevision)
    );
}

#[test]
fn old_generation_uia_action_rejected() {
    let mut p = publisher();
    p.publish_semantic_tree(
        7,
        1,
        vec![node("code", AccessibilityRole::Button)],
        FocusOwner::None,
    )
    .unwrap();
    let mut old = action("code", 1, AccessibilityAction::Invoke);
    old.context.generation = 6;
    assert_eq!(p.admit(&old), Err(AccessibilityError::StaleGeneration));
    old.context.generation = 7;
    old.context.window_id = "another-window".into();
    assert_eq!(p.admit(&old), Err(AccessibilityError::WrongWindow));
    p.close();
    assert_eq!(
        p.admit(&action("code", 1, AccessibilityAction::Invoke)),
        Err(AccessibilityError::Closed)
    );
}

#[test]
fn browser_boundary_has_no_privileged_children() {
    let mut p = publisher();
    let boundary = node("browser", AccessibilityRole::BrowserBoundary);
    let mut child = node("provider-delete", AccessibilityRole::Button);
    child.parent_id = Some("browser".into());
    assert_eq!(
        p.publish_semantic_tree(7, 1, vec![boundary.clone(), child], FocusOwner::None),
        Err(AccessibilityError::BrowserDescendant)
    );
    p.publish_semantic_tree(
        7,
        1,
        vec![boundary],
        FocusOwner::RetainedWebview("browser".into()),
    )
    .unwrap();
    for kind in [
        AccessibilityAction::Focus,
        AccessibilityAction::Invoke,
        AccessibilityAction::SetSelection { selected: true },
    ] {
        assert_eq!(
            p.admit(&action("browser", 1, kind)),
            Err(AccessibilityError::BrowserBoundary)
        );
    }
}

#[test]
fn disabled_control_cannot_invoke() {
    let mut p = publisher();
    let mut n = node("disabled", AccessibilityRole::Button);
    n.enabled = false;
    p.publish_semantic_tree(7, 1, vec![n], FocusOwner::None)
        .unwrap();
    assert_eq!(
        p.admit(&action("disabled", 1, AccessibilityAction::Invoke)),
        Err(AccessibilityError::Disabled)
    );
}

#[test]
fn keyboard_focus_transitions_between_native_and_retained_webviews() {
    let mut p = publisher();
    let nodes = vec![
        node("code", AccessibilityRole::Button),
        node("browser", AccessibilityRole::BrowserBoundary),
    ];
    p.publish_semantic_tree(7, 1, nodes.clone(), FocusOwner::Native("code".into()))
        .unwrap();
    assert_eq!(p.focus(), &FocusOwner::Native("code".into()));
    p.publish_semantic_tree(
        7,
        2,
        nodes.clone(),
        FocusOwner::RetainedWebview("browser".into()),
    )
    .unwrap();
    assert_eq!(p.focus(), &FocusOwner::RetainedWebview("browser".into()));
    // Admission itself never invents a focus transition; GPUI reports it after execution.
    assert!(p
        .admit(&action("code", 2, AccessibilityAction::Focus))
        .is_ok());
    assert_eq!(p.focus(), &FocusOwner::RetainedWebview("browser".into()));
    p.publish_semantic_tree(7, 3, nodes, FocusOwner::Native("code".into()))
        .unwrap();
    assert_eq!(p.focus(), &FocusOwner::Native("code".into()));
}

#[test]
fn malformed_tree_revokes_actionable_observation() {
    let mut p = publisher();
    let n = node("code", AccessibilityRole::Button);
    p.publish_semantic_tree(7, 1, vec![n.clone()], FocusOwner::None)
        .unwrap();
    assert_eq!(
        p.publish_semantic_tree(7, 2, vec![n.clone(), n.clone()], FocusOwner::None),
        Err(AccessibilityError::DuplicateId)
    );
    let mut bad = n.clone();
    bad.bounds.width = f64::NAN;
    assert_eq!(
        p.publish_semantic_tree(7, 2, vec![bad], FocusOwner::None),
        Err(AccessibilityError::InvalidNode)
    );
    assert_eq!(
        p.admit(&action("code", 1, AccessibilityAction::Invoke)),
        Err(AccessibilityError::Unpublished)
    );
    assert_eq!(
        p.publish_semantic_tree(7, 1, vec![n], FocusOwner::None),
        Err(AccessibilityError::StaleRevision)
    );
}

#[test]
fn closed_action_set_enforces_role_and_observed_focusability() {
    let mut p = publisher();
    let mut heading = node("heading", AccessibilityRole::Heading);
    heading.focusable = false;
    p.publish_semantic_tree(
        7,
        1,
        vec![
            heading,
            node("input", AccessibilityRole::TextInput),
            node("tab", AccessibilityRole::Tab),
            node("item", AccessibilityRole::ListItem),
        ],
        FocusOwner::None,
    )
    .unwrap();
    assert_eq!(
        p.admit(&action("heading", 1, AccessibilityAction::Focus)),
        Err(AccessibilityError::NotFocusable)
    );
    assert_eq!(
        p.admit(&action("input", 1, AccessibilityAction::Invoke)),
        Err(AccessibilityError::UnsupportedAction)
    );
    assert_eq!(
        p.admit(&action(
            "input",
            1,
            AccessibilityAction::SetSelection { selected: true }
        )),
        Err(AccessibilityError::UnsupportedAction)
    );
    assert!(p
        .admit(&action(
            "tab",
            1,
            AccessibilityAction::SetSelection { selected: true }
        ))
        .is_ok());
    assert!(p
        .admit(&action(
            "item",
            1,
            AccessibilityAction::SetSelection { selected: false }
        ))
        .is_ok());
    assert_eq!(
        p.admit(&action("missing", 1, AccessibilityAction::Invoke)),
        Err(AccessibilityError::UnknownControl)
    );
}

#[test]
fn mapping_uses_observed_bounds_and_omits_hidden_controls() {
    use app_control::InspectedControl;
    let mut shown = InspectedControl::new("code", "button", "Code", true, false);
    shown.bounds = serde_json::json!({"x":14., "y":25., "width":120., "height":35.});
    shown.disabled = true;
    shown.selected = true;
    let hidden = InspectedControl::new("secret", "textbox", "Secret", false, false);
    let mut browser = shown.clone();
    browser.id = "webview".into();
    browser.browser_boundary = true;
    let mapped = mapping::from_inspected_controls(&[shown, hidden, browser], |_| false).unwrap();
    assert_eq!(mapped.len(), 2);
    assert_eq!(mapped[0].bounds.x, 14.);
    assert!(!mapped[0].enabled);
    assert!(mapped[0].selected);
    assert!(
        !mapped[0].focusable,
        "a button role does not prove keyboard focusability"
    );
    assert_eq!(mapped[1].role, AccessibilityRole::BrowserBoundary);
    let unknown = InspectedControl::new("unknown", "arbitrary-exec", "Unknown", true, false);
    assert_eq!(
        mapping::from_inspected_controls(&[unknown], |_| false),
        Err(AccessibilityError::InvalidNode)
    );
}

#[test]
fn native_elements_use_framework_roles_and_preserve_input_ownership() {
    use gpui_kit::{div, Element, InteractiveElement, Role};
    use std::{cell::RefCell, rc::Rc};
    let n = node("code", AccessibilityRole::Button);
    let element = mapping::apply_control_semantics(div().id("code"), &n).unwrap();
    assert_eq!(element.a11y_role(), Some(Role::Button));
    let mut p = publisher();
    p.publish_semantic_tree(7, 1, vec![n], FocusOwner::None)
        .unwrap();
    let _control = mapping::bind_control_actions(
        Rc::new(RefCell::new(p)),
        action("code", 1, AccessibilityAction::Focus).context,
        1,
        "code".into(),
        |_| false,
        |_, _, _| {},
    );
    assert_eq!(
        mapping::gpui_role(AccessibilityRole::BrowserBoundary),
        Role::Pane
    );
    assert_eq!(
        mapping::gpui_role(AccessibilityRole::ListItem),
        Role::ListBoxOption
    );
    assert!(mapping::apply_control_semantics(
        div().id("input"),
        &node("input", AccessibilityRole::TextInput)
    )
    .is_err());
}

#[test]
fn invalid_parent_and_focus_cannot_claim_native_authority() {
    let mut p = publisher();
    let mut a = node("a", AccessibilityRole::Button);
    let mut b = node("b", AccessibilityRole::Button);
    a.parent_id = Some("b".into());
    b.parent_id = Some("a".into());
    assert_eq!(
        p.publish_semantic_tree(7, 1, vec![a, b], FocusOwner::None),
        Err(AccessibilityError::InvalidParent)
    );
    assert_eq!(
        p.publish_semantic_tree(
            7,
            1,
            vec![node("browser", AccessibilityRole::BrowserBoundary)],
            FocusOwner::Native("browser".into())
        ),
        Err(AccessibilityError::InvalidFocus)
    );
    assert_eq!(
        p.publish_semantic_tree(
            7,
            1,
            vec![node("code", AccessibilityRole::Button)],
            FocusOwner::RetainedWebview("code".into())
        ),
        Err(AccessibilityError::InvalidFocus)
    );
}

#[test]
fn windows_selection_item_toggle_is_closed_and_observation_bound() {
    use gpui_kit::AccessibleAction;
    let mut item = node("item", AccessibilityRole::ListItem);
    assert_eq!(
        mapping::native_action_for(&item, AccessibleAction::Click),
        Some(AccessibilityAction::SetSelection { selected: true })
    );
    item.selected = true;
    assert_eq!(
        mapping::native_action_for(&item, AccessibleAction::Click),
        Some(AccessibilityAction::SetSelection { selected: false })
    );
    assert_eq!(
        mapping::native_action_for(&item, AccessibleAction::SetValue),
        None
    );
    assert_eq!(
        mapping::native_action_for(&item, AccessibleAction::CustomAction),
        None
    );
    item.enabled = false;
    assert_eq!(
        mapping::native_action_for(&item, AccessibleAction::Click),
        None
    );
    assert_eq!(
        mapping::native_action_for(
            &node("browser", AccessibilityRole::BrowserBoundary),
            AccessibleAction::Focus
        ),
        None
    );
}

#[gpui_kit::test]
fn bound_callbacks_reject_fallback_cases_without_route_or_focus_effects(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::AccessibleAction;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let cx = cx.add_empty_window();
    for case in [
        "failed-publication-rebind",
        "disabled",
        "boundary",
        "unsupported",
        "not-focusable",
        "wrong-generation",
        "wrong-revision",
        "closed-after-bind",
        "revoked-lifetime",
    ] {
        cx.update(|window, cx| {
            let sentinel = cx.focus_handle();
            let target = cx.focus_handle();
            let tracked_target = target.clone();
            window.focus(&sentinel, cx);
            let count = Rc::new(Cell::new(0));
            let mut n = node("controlled", AccessibilityRole::Button);
            match case {
                "disabled" => n.enabled = false,
                "boundary" => n.role = AccessibilityRole::BrowserBoundary,
                "unsupported" => {
                    n.role = AccessibilityRole::Heading;
                    n.focusable = false;
                }
                "not-focusable" => n.focusable = false,
                _ => {}
            }
            let mut p = publisher();
            p.publish_semantic_tree(7, 1, vec![n], FocusOwner::None)
                .unwrap();
            if case == "failed-publication-rebind" {
                assert!(p
                    .publish_semantic_tree(7, 1, vec![], FocusOwner::None)
                    .is_err());
            }
            let p = Rc::new(RefCell::new(p));
            let mut context = action("controlled", 1, AccessibilityAction::Focus).context;
            if case == "wrong-generation" {
                context.generation = 6;
            }
            let effects = count.clone();
            let control = mapping::bind_control_actions(
                p.clone(),
                context,
                if case == "wrong-revision" { 0 } else { 1 },
                "controlled".into(),
                move |_| case != "revoked-lifetime",
                move |_, window, cx| {
                    effects.set(effects.get() + 1);
                    window.focus(&target, cx);
                },
            )
            .track_focus(&tracked_target);
            if case == "closed-after-bind" {
                p.borrow_mut().close();
            }
            let actions = if case == "not-focusable" {
                vec![AccessibleAction::Focus]
            } else {
                vec![AccessibleAction::Focus, AccessibleAction::Click]
            };
            for kind in actions {
                assert!(
                    control.test_route(kind, window, cx),
                    "{case}: missing {kind:?} interceptor permits GPUI fallback"
                );
                assert_eq!(count.get(), 0, "{case}: rejected callback dispatched");
                assert!(
                    sentinel.is_focused(window),
                    "{case}: rejected callback changed actual headless focus"
                );
            }
        });
    }
}

#[test]
fn guarded_control_has_no_additive_listener_or_inner_deref_escape() {
    // These become ambiguous compile errors if either escape trait is added.
    trait AmbiguousIfInteractive<A> {
        fn marker() {}
    }
    impl<T> AmbiguousIfInteractive<()> for T {}
    impl<T: gpui_kit::InteractiveElement> AmbiguousIfInteractive<u8> for T {}
    let _ = <mapping::GuardedControl as AmbiguousIfInteractive<_>>::marker;
    trait AmbiguousIfDeref<A> {
        fn marker() {}
    }
    impl<T> AmbiguousIfDeref<()> for T {}
    impl<T: std::ops::Deref> AmbiguousIfDeref<u8> for T {}
    let _ = <mapping::GuardedControl as AmbiguousIfDeref<_>>::marker;
}

#[gpui_kit::test]
fn bound_callbacks_execute_valid_native_route_and_focus_once(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::AccessibleAction;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        let sentinel = cx.focus_handle();
        let target = cx.focus_handle();
        let tracked_target = target.clone();
        window.focus(&sentinel, cx);
        let effects = Rc::new(Cell::new(0));
        let routes = effects.clone();
        let mut p = publisher();
        p.publish_semantic_tree(
            7,
            1,
            vec![node("controlled", AccessibilityRole::Button)],
            FocusOwner::None,
        )
        .unwrap();
        let control = mapping::bind_control_actions(
            Rc::new(RefCell::new(p)),
            action("controlled", 1, AccessibilityAction::Focus).context,
            1,
            "controlled".into(),
            |_| true,
            move |request, window, cx| match request.action {
                AccessibilityAction::Invoke => routes.set(routes.get() + 1),
                AccessibilityAction::Focus => window.focus(&target, cx),
                _ => panic!("unexpected selection"),
            },
        )
        .track_focus(&tracked_target);
        assert!(control.test_route(AccessibleAction::Click, window, cx));
        assert_eq!(effects.get(), 1);
        assert!(sentinel.is_focused(window));
        assert!(control.test_route(AccessibleAction::Focus, window, cx));
        assert!(!sentinel.is_focused(window));
        assert_eq!(effects.get(), 1);
    });
}

#[gpui_kit::test]
fn painted_frame_actions_keep_their_own_published_revision(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::AccessibleAction;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        let publisher = Rc::new(RefCell::new(publisher()));
        let hits = Rc::new(Cell::new(0));
        let semantics = mapping::FrameControlSemantics {
            id: "controlled".into(),
            role: AccessibilityRole::Button,
            label: "Label controlled".into(),
            enabled: true,
            selected: false,
            focusable: true,
        };
        let make = |token: mapping::FrameActionToken| {
            let hits = hits.clone();
            mapping::bind_frame_control_actions(
                publisher.clone(),
                action("controlled", 1, AccessibilityAction::Invoke).context,
                token,
                semantics.clone(),
                |_| true,
                move |_, _, _| hits.set(hits.get() + 1),
            )
        };
        let first = mapping::FrameActionToken::default();
        let old = make(first.clone());
        assert!(old.test_route(AccessibleAction::Click, window, cx));
        assert_eq!(hits.get(), 0, "unpainted frame cannot admit");
        publisher
            .borrow_mut()
            .publish_semantic_tree(
                7,
                1,
                vec![node("controlled", AccessibilityRole::Button)],
                FocusOwner::None,
            )
            .unwrap();
        assert!(first.arm(&publisher.borrow(), 1));
        assert!(!first.arm(&publisher.borrow(), 1), "frame is one-shot");
        old.test_route(AccessibleAction::Click, window, cx);
        assert_eq!(hits.get(), 1);
        let unchanged = mapping::FrameActionToken::default();
        let same = make(unchanged.clone());
        assert!(
            unchanged.arm(&publisher.borrow(), 1),
            "unchanged published signature reuses revision"
        );
        same.test_route(AccessibleAction::Click, window, cx);
        assert_eq!(hits.get(), 2);
        let next = mapping::FrameActionToken::default();
        let current = make(next.clone());
        publisher
            .borrow_mut()
            .publish_semantic_tree(
                7,
                2,
                vec![node("controlled", AccessibilityRole::Button)],
                FocusOwner::None,
            )
            .unwrap();
        assert!(next.arm(&publisher.borrow(), 2));
        old.test_route(AccessibleAction::Click, window, cx);
        assert_eq!(hits.get(), 2, "old frame must remain stale");
        current.test_route(AccessibleAction::Click, window, cx);
        assert_eq!(hits.get(), 3);
        let failed = mapping::FrameActionToken::default();
        let failed_control = make(failed.clone());
        assert!(publisher
            .borrow_mut()
            .publish_semantic_tree(7, 2, vec![], FocusOwner::None)
            .is_err());
        assert!(!failed.arm(&publisher.borrow(), 2));
        failed_control.test_route(AccessibleAction::Click, window, cx);
        assert_eq!(hits.get(), 3);
    });
}

#[gpui_kit::test]
fn disabled_frame_does_not_advertise_or_dispatch_actions(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::AccessibleAction;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        let mut n = node("controlled", AccessibilityRole::Button);
        n.enabled = false;
        let publisher = Rc::new(RefCell::new(publisher()));
        let token = mapping::FrameActionToken::default();
        let hits = Rc::new(Cell::new(0));
        let seen = hits.clone();
        let control = mapping::bind_frame_control_actions(
            publisher.clone(),
            action("controlled", 1, AccessibilityAction::Invoke).context,
            token.clone(),
            mapping::FrameControlSemantics {
                id: n.id.clone(),
                role: n.role,
                label: n.label.clone(),
                enabled: false,
                selected: false,
                focusable: true,
            },
            |_| true,
            move |_, _, _| seen.set(seen.get() + 1),
        );
        publisher
            .borrow_mut()
            .publish_semantic_tree(7, 1, vec![n], FocusOwner::None)
            .unwrap();
        assert!(token.arm(&publisher.borrow(), 1));
        control.test_route(AccessibleAction::Click, window, cx);
        control.test_route(AccessibleAction::Focus, window, cx);
        assert_eq!(hits.get(), 0);
    });
}

#[gpui_kit::test]
fn mismatched_or_absent_measured_nodes_cannot_dispatch(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::AccessibleAction;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        for mismatch in ["label", "enabled", "absent"] {
            let publisher = Rc::new(RefCell::new(publisher()));
            let token = mapping::FrameActionToken::default();
            let hits = Rc::new(Cell::new(0));
            let effect = hits.clone();
            let intended = node("controlled", AccessibilityRole::Button);
            let control = mapping::bind_frame_control_actions(
                publisher.clone(),
                action("controlled", 1, AccessibilityAction::Invoke).context,
                token.clone(),
                mapping::FrameControlSemantics {
                    id: intended.id.clone(),
                    role: intended.role,
                    label: intended.label.clone(),
                    enabled: intended.enabled,
                    selected: intended.selected,
                    focusable: intended.focusable,
                },
                |_| true,
                move |_, _, _| effect.set(effect.get() + 1),
            );
            let mut observed = intended;
            match mismatch {
                "label" => observed.label = "Different".into(),
                "enabled" => observed.enabled = false,
                _ => observed.id = "other".into(),
            }
            publisher
                .borrow_mut()
                .publish_semantic_tree(7, 1, vec![observed], FocusOwner::None)
                .unwrap();
            assert!(!token.arm(&publisher.borrow(), 1));
            control.test_route(AccessibleAction::Click, window, cx);
            assert_eq!(hits.get(), 0, "{mismatch}");
        }
        // A clipped node is not published: a different visible node can arm the
        // frame, but the absent control still fails the publisher's admission.
        let publisher = Rc::new(RefCell::new(publisher()));
        let token = mapping::FrameActionToken::default();
        let hits = Rc::new(Cell::new(0));
        let make = |id: &str| {
            let node = node(id, AccessibilityRole::Button);
            let hits = hits.clone();
            mapping::bind_frame_control_actions(
                publisher.clone(),
                action(id, 1, AccessibilityAction::Invoke).context,
                token.clone(),
                mapping::FrameControlSemantics {
                    id: node.id,
                    role: node.role,
                    label: node.label,
                    enabled: node.enabled,
                    selected: node.selected,
                    focusable: node.focusable,
                },
                |_| true,
                move |_, _, _| hits.set(hits.get() + 1),
            )
        };
        let visible = make("visible");
        let clipped = make("clipped");
        publisher
            .borrow_mut()
            .publish_semantic_tree(
                7,
                1,
                vec![node("visible", AccessibilityRole::Button)],
                FocusOwner::None,
            )
            .unwrap();
        assert!(token.arm(&publisher.borrow(), 1));
        clipped.test_route(AccessibleAction::Click, window, cx);
        assert_eq!(hits.get(), 0);
        visible.test_route(AccessibleAction::Click, window, cx);
        assert_eq!(hits.get(), 1);
    });
}
