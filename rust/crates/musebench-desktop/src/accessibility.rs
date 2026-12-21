//! One projection from app-control observations into GPUI's existing provider.
use crate::app_control::InspectedControl;
use gpui_kit::{
    component::button::Button,
    div, AccessibleAction, AnyElement, App, ClickEvent, Div, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, RenderOnce, Role, Stateful, StatefulInteractiveElement,
    StyleRefinement, Styled, Window,
};
use musebench_platform::{accessibility::*, services::NativeActionContext};
use std::{cell::{Cell, RefCell}, rc::Rc};

#[path="direct_button_activation.rs"] mod button_activation;
pub(crate) use button_activation::{DirectButtonActivation, DirectControlActivation, tab_target};

pub(crate) fn personal_route_diagnostic(message: std::fmt::Arguments<'_>) {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        OnceLock,
    };
    static ENABLED: OnceLock<bool> = OnceLock::new();
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    if !*ENABLED.get_or_init(|| {
        std::env::var_os("MUSEBENCH_PERSONAL_ROUTE_DIAGNOSTIC").is_some_and(|v| v == "1")
    }) {
        return;
    }
    if COUNT.fetch_add(1, Ordering::Relaxed) >= 128 {
        return;
    }
    eprintln!("personal-route-diagnostic: {message}");
}

pub fn from_inspected_controls(
    controls: &[InspectedControl],
    is_focusable: impl Fn(&str) -> bool,
) -> Result<Vec<AccessibilityNode>, AccessibilityError> {
    controls
        .iter()
        .filter(|control| control.visible)
        .map(|control| {
            let role = if control.browser_boundary {
                AccessibilityRole::BrowserBoundary
            } else {
                match control.role.as_str() {
                    "button" => AccessibilityRole::Button,
                    "textbox" | "multiline-textbox" => AccessibilityRole::TextInput,
                    "tab" => AccessibilityRole::Tab,
                    "listitem" | "option" => AccessibilityRole::ListItem,
                    "heading" => AccessibilityRole::Heading,
                    _ => return Err(AccessibilityError::InvalidNode),
                }
            };
            let number = |name| {
                control
                    .bounds
                    .get(name)
                    .and_then(serde_json::Value::as_f64)
                    .ok_or(AccessibilityError::InvalidNode)
            };
            let bounds = ObservedBounds {
                x: number("x")?,
                y: number("y")?,
                width: number("width")?,
                height: number("height")?,
            };
            if !bounds.valid() {
                return Err(AccessibilityError::InvalidNode);
            }
            Ok(AccessibilityNode {
                id: control.id.clone(),
                parent_id: None,
                role,
                label: control.label.clone(),
                enabled: !control.disabled,
                selected: control.selected,
                focusable: is_focusable(&control.id),
                bounds,
            })
        })
        .collect()
}

pub fn gpui_role(role: AccessibilityRole) -> Role {
    match role {
        AccessibilityRole::Button => Role::Button,
        AccessibilityRole::TextInput => Role::TextInput,
        AccessibilityRole::Tab => Role::Tab,
        AccessibilityRole::ListItem => Role::ListBoxOption,
        AccessibilityRole::Heading => Role::Heading,
        AccessibilityRole::BrowserBoundary => Role::Pane,
    }
}

pub fn native_action_for(
    node: &AccessibilityNode,
    action: AccessibleAction,
) -> Option<AccessibilityAction> {
    if !node.enabled || node.role == AccessibilityRole::BrowserBoundary {
        return None;
    }
    match action {
        AccessibleAction::Focus if node.focusable => Some(AccessibilityAction::Focus),
        AccessibleAction::Click => match node.role {
            AccessibilityRole::Button => Some(AccessibilityAction::Invoke),
            // The Windows SelectionItem provider emits Click only when the
            // requested selection differs from its observed selected state.
            AccessibilityRole::Tab | AccessibilityRole::ListItem => {
                Some(AccessibilityAction::SetSelection {
                    selected: !node.selected,
                })
            }
            _ => None,
        },
        _ => None,
    }
}

/// Decorate an existing shell control, using its stable element/ancestor IDs.
/// GPUI supplies actual prepaint bounds; never replace those with JSON bounds.
/// Do not wrap a native input: its component owns text patterns/synthetic runs.
pub fn apply_control_semantics(
    element: Stateful<Div>,
    node: &AccessibilityNode,
) -> Result<Stateful<Div>, AccessibilityError> {
    if node.role == AccessibilityRole::TextInput {
        return Err(AccessibilityError::UnsupportedAction);
    }
    let enabled = node.enabled;
    let supports_focus = native_action_for(node, AccessibleAction::Focus).is_some();
    let supports_click = native_action_for(node, AccessibleAction::Click).is_some();
    Ok(element
        .role(gpui_role(node.role))
        .accessibility_id(node.id.clone())
        .aria_label(node.label.clone())
        .aria_selected(node.selected)
        .tab_stop(node.focusable && enabled)
        .a11y_synthetic_children(move |builder| {
            if !enabled {
                builder.parent_node().set_disabled();
            }
            // Rejecting callbacks must exist for queued requests, but unsupported
            // actions must not be advertised to new accessibility observations.
            if !supports_focus {
                builder.parent_node().remove_action(AccessibleAction::Focus);
            }
            if !supports_click {
                builder.parent_node().remove_action(AccessibleAction::Click);
            }
        }))
}

/// Semantics chosen at render time; geometry is established only by paint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FrameControlSemantics {
    pub id: String,
    pub role: AccessibilityRole,
    pub label: String,
    pub enabled: bool,
    pub selected: bool,
    pub focusable: bool,
}
impl FrameControlSemantics {
    fn matches(&self, node: &AccessibilityNode) -> bool {
        self.id == node.id
            && node.parent_id.is_none()
            && self.role == node.role
            && self.label == node.label
            && self.enabled == node.enabled
            && self.selected == node.selected
            && self.focusable == node.focusable
    }
    fn action(&self, action: AccessibleAction) -> Option<AccessibilityAction> {
        if !self.enabled || self.role == AccessibilityRole::BrowserBoundary {
            return None;
        }
        match action {
            AccessibleAction::Focus if self.focusable => Some(AccessibilityAction::Focus),
            AccessibleAction::Click if self.role == AccessibilityRole::Button => {
                Some(AccessibilityAction::Invoke)
            }
            AccessibleAction::Click
                if matches!(
                    self.role,
                    AccessibilityRole::Tab | AccessibilityRole::ListItem
                ) =>
            {
                Some(AccessibilityAction::SetSelection {
                    selected: !self.selected,
                })
            }
            _ => None,
        }
    }
}
/// One immutable-after-paint binding for exactly the controls rendered in a frame.
#[derive(Clone, Default)]
pub(crate) struct FrameActionToken {
    revision: Rc<Cell<Option<u64>>>,
    expected: Rc<RefCell<Vec<FrameControlSemantics>>>,
}
impl FrameActionToken {
    fn register(&self, semantics: FrameControlSemantics) {
        assert!(self.revision.get().is_none());
        self.expected.borrow_mut().push(semantics);
    }
    pub(crate) fn arm(&self, publisher: &AccessibilityPublisher, revision: u64) -> bool {
        if self.revision.get().is_some() {
            return false;
        }
        let (current, published) = publisher.diagnostic_revision_state();
        let expected = self.expected.borrow();
        if !published
            || current != Some(revision)
            || !publisher
                .nodes()
                .iter()
                .all(|node| expected.iter().any(|entry| entry.matches(node)))
        {
            return false;
        }
        self.revision.set(Some(revision));
        true
    }
    fn revision(&self) -> Option<u64> {
        self.revision.get()
    }
}

type ControlCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Fresh controlled node: callers can style it, add content and track focus,
/// but cannot add or inherit accessibility handlers alongside its guard.
#[derive(IntoElement)]
pub struct GuardedControl {
    element: Stateful<Div>,
    #[cfg(test)]
    #[allow(
        dead_code,
        reason = "Test-only callback seam is read by dedicated accessibility integration tests"
    )]
    callbacks: Vec<(AccessibleAction, ControlCallback)>,
}
impl Styled for GuardedControl {
    fn style(&mut self) -> &mut StyleRefinement {
        self.element.style()
    }
}
impl ParentElement for GuardedControl {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.element.extend(elements);
    }
}
impl RenderOnce for GuardedControl {
    #[inline(never)]
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.element
    }
}
impl GuardedControl {
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.element = self.element.track_focus(focus);
        self
    }
    #[cfg(test)]
    #[allow(
        dead_code,
        reason = "Test-only callback seam is exercised by dedicated accessibility integration tests"
    )]
    pub fn test_route(&self, action: AccessibleAction, window: &mut Window, cx: &mut App) -> bool {
        let mut matched = false;
        for (_, callback) in self.callbacks.iter().filter(|(kind, _)| *kind == action) {
            // GPUI executes every matching listener; never hide duplicates by
            // invoking only the first callback in this test seam.
            matched = true;
            callback(window, cx);
        }
        matched
    }
}

/// Construct the sole controlled node instead of accepting an arbitrary Div
/// whose private GPUI listener list could contain an additional unguarded action.
pub fn bind_control_actions(
    publisher: Rc<RefCell<AccessibilityPublisher>>,
    context: NativeActionContext,
    revision: u64,
    control_id: String,
    is_live: impl Fn(&NativeActionContext) -> bool + 'static,
    dispatch: impl Fn(AdmittedAction, &mut Window, &mut App) + 'static,
) -> GuardedControl {
    let node = publisher
        .borrow()
        .nodes()
        .iter()
        .find(|node| node.id == control_id)
        .cloned();
    let semantics = node.map(|node| FrameControlSemantics {
        id: node.id,
        role: node.role,
        label: node.label,
        enabled: node.enabled,
        selected: node.selected,
        focusable: node.focusable,
    });
    bind_control_actions_inner(
        publisher,
        context,
        control_id,
        semantics,
        move || Some(revision),
        is_live,
        dispatch,
    )
}

pub(crate) fn bind_frame_control_actions(
    publisher: Rc<RefCell<AccessibilityPublisher>>,
    context: NativeActionContext,
    token: FrameActionToken,
    semantics: FrameControlSemantics,
    is_live: impl Fn(&NativeActionContext) -> bool + 'static,
    dispatch: impl Fn(AdmittedAction, &mut Window, &mut App) + 'static,
) -> GuardedControl {
    token.register(semantics.clone());
    let control_id = semantics.id.clone();
    bind_control_actions_inner(
        publisher,
        context,
        control_id,
        Some(semantics),
        move || token.revision(),
        is_live,
        dispatch,
    )
}

fn bind_control_actions_inner(
    publisher: Rc<RefCell<AccessibilityPublisher>>,
    context: NativeActionContext,
    control_id: String,
    semantics: Option<FrameControlSemantics>,
    revision: impl Fn() -> Option<u64> + 'static,
    is_live: impl Fn(&NativeActionContext) -> bool + 'static,
    dispatch: impl Fn(AdmittedAction, &mut Window, &mut App) + 'static,
) -> GuardedControl {
    let mut element = div().id(control_id.clone());
    #[cfg(test)]
    let mut callbacks = Vec::new();
    if let Some(node) = &semantics {
        if node.role != AccessibilityRole::TextInput {
            let enabled = node.enabled;
            let supports_focus = node.action(AccessibleAction::Focus).is_some();
            let supports_click = node.action(AccessibleAction::Click).is_some();
            element = element
                .role(gpui_role(node.role))
                .accessibility_id(node.id.clone())
                .aria_label(node.label.clone())
                .aria_selected(node.selected)
                .tab_stop(node.focusable && enabled)
                .a11y_synthetic_children(move |builder| {
                    if !enabled {
                        builder.parent_node().set_disabled();
                    }
                    if !supports_focus {
                        builder.parent_node().remove_action(AccessibleAction::Focus);
                    }
                    if !supports_click {
                        builder.parent_node().remove_action(AccessibleAction::Click);
                    }
                });
        }
    }
    let revision = Rc::new(revision);
    let dispatch = Rc::new(dispatch);
    let is_live = Rc::new(is_live);
    // GPUI falls back to synthetic clicks/direct focus only if no listener
    // matches. Install both interceptors even when there is nothing to admit.
    for gpui_action in [AccessibleAction::Focus, AccessibleAction::Click] {
        let action = semantics.as_ref().and_then(|node| node.action(gpui_action));
        let context = context.clone();
        let control_id = control_id.clone();
        let revision = revision.clone();
        let publisher = publisher.clone();
        let diagnostic_personal = control_id == "native.library";
        let dispatch = dispatch.clone();
        let is_live = is_live.clone();
        let callback: ControlCallback = Rc::new(move |window, cx| {
            let Some((action, revision)) = action.zip(revision()) else {
                if diagnostic_personal {
                    personal_route_diagnostic(format_args!("guard control=library outcome=no-request"));
                }
                return;
            };
            let request = AccessibilityActionRequest {
                context: context.clone(),
                revision,
                control_id: control_id.clone(),
                action,
            };
            if !is_live(&request.context) {
                if diagnostic_personal {
                    personal_route_diagnostic(format_args!(
                        "guard control=library outcome=not-live rendered_revision={}", request.revision
                    ));
                }
                return;
            }
            let (admitted, current, published) = {
                let guard = publisher.borrow();
                let (current, published) = guard.diagnostic_revision_state();
                (guard.admit(&request), current, published)
            };
            if diagnostic_personal {
                personal_route_diagnostic(format_args!(
                    "guard control=library action={:?} rendered_revision={} current_revision={:?} published={} outcome={:?}",
                    request.action, request.revision, current, published, admitted.as_ref().map(|_| ()).map_err(|e| e)
                ));
            }
            if let Ok(admitted) = admitted {
                dispatch(admitted, window, cx);
            }
        });
        #[cfg(test)]
        callbacks.push((gpui_action, callback.clone()));
        if gpui_action == AccessibleAction::Click {
            let pointer_callback = callback.clone();
            element = element.on_click(move |_, window, cx| pointer_callback(window, cx));
        }
        element = element.on_a11y_action(gpui_action, move |_, window, cx| callback(window, cx));
    }
    GuardedControl {
        element,
        #[cfg(test)]
        callbacks,
    }
}
