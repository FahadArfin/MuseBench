use gpui_kit::{
    component::{button::Button, Disableable},
    *,
};
use std::rc::Rc;

/// GPUI only applies Div::tab_stop to automatically created handles. For
/// track_focus the tab order comes from the registered handle itself.
pub(crate) fn tab_target(handle: &FocusHandle, enabled: bool) -> FocusHandle {
    let current = handle.clone();
    if current.tab_stop == enabled { current } else { current.tab_stop(enabled) }
}

pub(crate) trait DirectButtonActivation {
    fn on_activate(
        self,
        disabled: bool,
        activate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self;
}

/// Custom controls retain their own IDs, roles and focus behavior. A press
/// target (for example, a note on a drawing surface) must consume mouse-down
/// before its parent starts a gesture. Semantic activation needs no pointer.
pub(crate) trait DirectControlActivation {
    fn on_control_click(
        self,
        disabled: bool,
        activate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self;

    fn on_control_press(
        self,
        disabled: bool,
        activate: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self;
}

// Register on the visible element itself. If no listener consumes Invoke,
// GPUI clicks the layout box center, which may be clipped or covered by an
// unrelated control. Consume stale requests even on a disabled frame.
fn bind_semantic_click<E: StatefulInteractiveElement>(
    element: E,
    disabled: bool,
    activate: impl Fn(&mut Window, &mut App) + 'static,
) -> E {
    let element = element.on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
        if !disabled && window.is_visible() {
            activate(window, cx);
        }
    });
    if disabled {
        element.a11y_synthetic_children(|builder| {
            builder.parent_node().set_disabled();
            builder.parent_node().remove_action(AccessibleAction::Click);
        })
    } else {
        element
    }
}

impl DirectControlActivation for Stateful<Div> {
    fn on_control_click(
        self,
        disabled: bool,
        activate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let activate = Rc::new(activate);
        let control = if disabled {
            self
        } else {
            let click = activate.clone();
            self.on_click(move |event, window, cx| click(event, window, cx))
        };
        bind_semantic_click(control, disabled, move |window, cx| {
            activate(&ClickEvent::default(), window, cx)
        })
    }

    fn on_control_press(
        self,
        disabled: bool,
        activate: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        let activate = Rc::new(activate);
        let press = activate.clone();
        let control = self.on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            if !disabled { press(window, cx); }
        });
        bind_semantic_click(control, disabled, move |window, cx| activate(window, cx))
    }
}

// The kit forwards InteractiveElement to its existing ID-bearing base but
// does not implement the stateful extension trait on its facade.
struct ButtonActions(Button);

impl InteractiveElement for ButtonActions {
    fn interactivity(&mut self) -> &mut gpui_kit::Interactivity {
        self.0.interactivity()
    }
}

impl StatefulInteractiveElement for ButtonActions {}

impl DirectButtonActivation for Button {
    fn on_activate(
        self,
        disabled: bool,
        activate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let activate = Rc::new(activate);
        let ordinary_click = activate.clone();
        let button = ButtonActions(self.disabled(disabled).on_click(move |event, window, cx| {
            if !disabled { ordinary_click(event, window, cx); }
        }));
        bind_semantic_click(button, disabled, move |window, cx| {
            activate(&ClickEvent::default(), window, cx)
        }).0
    }
}

#[cfg(test)]
mod tracked_tab_tests {
    use super::tab_target;
    use gpui_kit::{
        div, px, Context, FocusHandle, InteractiveElement, IntoElement, ParentElement,
        Render, Styled, TestAppContext, Window,
    };

    struct Targets {
        handles: [FocusHandle; 3],
        middle_enabled: bool,
    }

    impl Render for Targets {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut row = div().id("tab-order").tab_group().size_full();
            for (index, handle) in self.handles.iter().enumerate() {
                let enabled = index != 1 || self.middle_enabled;
                row = row.child(div().id(("target", index)).size(px(24.))
                    .track_focus(&tab_target(handle, enabled)));
            }
            row
        }
    }

    #[gpui_kit::test]
    fn tracked_controls_follow_tab_order_and_skip_disabled_targets(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(|_, cx| Targets {
            handles: std::array::from_fn(|_| cx.focus_handle()),
            middle_enabled: true,
        });
        let handles = cx.update(|_, cx| view.read(cx).handles.clone());
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            handles[0].focus(window, cx);
            window.focus_next(cx);
            assert!(handles[1].is_focused(window));
            window.focus_next(cx);
            assert!(handles[2].is_focused(window));
            window.focus_prev(cx);
            assert!(handles[1].is_focused(window));
            handles[0].focus(window, cx);
            view.update(cx, |v, cx| { v.middle_enabled = false; cx.notify(); });
            window.draw(cx).clear(cx);
            window.focus_next(cx);
            assert!(handles[2].is_focused(window));
            window.focus_prev(cx);
            assert!(handles[0].is_focused(window));
        });
    }
}
