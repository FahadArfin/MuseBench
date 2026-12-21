//! Local caption color preview. Only Apply issues an edit to the saved cue.
use super::*;
use gpui_kit::component::ActiveTheme;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy)]
struct Draft {
    target: usize,
    channels: [u8; 4],
}

impl Draft {
    fn hex(self) -> String {
        let [r, g, b, a] = self.channels;
        if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") }
        else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
    }
}

struct Palette {
    draft: Option<Draft>,
    focus: [FocusHandle; 4],
    dragging: Option<usize>,
}

#[derive(IntoElement)]
struct Picker {
    key: SharedString,
    id: String,
    sample: String,
    saved: [u32; 2],
    index: Arc<ClipIndex>,
    owner: WeakEntity<OrdinaryStartupView>,
    busy: bool,
}

pub(super) fn picker(
    cue: &Cue, saved: [u32; 2], panel: &Panel, index: &Arc<ClipIndex>, busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> AnyElement {
    Picker {
        key: format!("work.caption.palette.{}.{:08x}.{:08x}.{}",
            panel.seconds.entity_id(), saved[0], saved[1], cue.id).into(),
        id: cue.id.clone(),
        sample: if cue.text.trim().is_empty() { "Sample caption".into() } else { cue.text.clone() },
        saved, index: index.clone(),
        owner: cx.weak_entity(), busy,
    }.into_any_element()
}

fn set_channel(state: &Entity<Palette>, channel: usize, value: u8, cx: &mut App) {
    state.update(cx, |palette, cx| {
        let Some(draft) = &mut palette.draft else { return; };
        if draft.channels[channel] != value {
            draft.channels[channel] = value;
            cx.notify();
        }
    });
}

fn from_pointer(bounds: Bounds<Pixels>, x: Pixels) -> u8 {
    let width = (f32::from(bounds.size.width) - 14.).max(1.);
    ((f32::from(x - bounds.left()) - 7.) / width * 255.).round().clamp(0., 255.) as u8
}

fn slider(
    state: &Entity<Palette>, draft: Draft, channel: usize, busy: bool, cx: &App,
) -> Div {
    let name = ["Red", "Green", "Blue", "Opacity"][channel];
    let target = ["text", "background"][draft.target];
    let value = draft.channels[channel];
    let bounds = Rc::new(Cell::new(None));
    let measured = bounds.clone();
    let gradient = gpui_kit::canvas(move |b, _, _| measured.set(Some(b)), move |b, _, w, _| {
        let width = (f32::from(b.size.width) - 14.).max(1.);
        let x = b.left() + px(7.);
        let y = b.top() + b.size.height / 2.;
        let mut paint = |left: f32, top: f32, width: f32, height: f32, color: u32| {
            w.paint_quad(fill(Bounds::new(point(x + px(left), y + px(top)),
                gpui_kit::size(px(width), px(height))), rgba(color)));
        };
        let step = width / 64.;
        for i in 0..64 {
            let left = i as f32 * step;
            let mut bytes = draft.channels;
            // RGB channels remain visible even when the saved color is transparent.
            bytes[3] = 255;
            bytes[channel] = ((i * 255 + 31) / 63) as u8;
            if channel == 3 {
                let (a, b) = if (i / 2) % 2 == 0 { (0xb0b0b0ff, 0xffffffff) } else { (0xffffffff, 0xb0b0b0ff) };
                paint(left, -7., step + 0.5, 7., a);
                paint(left, 0., step + 0.5, 7., b);
            }
            paint(left, -7., step + 0.5, 14., u32::from_be_bytes(bytes));
        }
        let thumb = width * f32::from(value) / 255.;
        paint(thumb - 4., -10., 8., 20., 0x17191dff);
        paint(thumb - 2., -8., 4., 16., 0xffffffff);
    }).size_full();
    let mut surface = div().id(("work.caption.palette.channel", channel)).h(px(28.)).flex_1().min_w_0()
        .role(Role::Slider).aria_label(format!("Caption {target} · {name}")).aria_value(value.to_string())
        .aria_orientation(gpui_kit::accesskit::Orientation::Horizontal)
        .aria_min_numeric_value(0.).aria_max_numeric_value(255.).aria_numeric_value_step(1.)
        .aria_numeric_value(f64::from(value)).child(gradient);
    if busy {
        surface = surface.a11y_synthetic_children(|builder| builder.parent_node().set_disabled());
    } else {
        let focus = state.read(cx).focus[channel].clone();
        let down = state.clone();
        let moving = state.clone();
        let keys = state.clone();
        let release = state.clone();
        let released_bounds = bounds.clone();
        let release = move |e: &MouseUpEvent, _: &mut Window, cx: &mut App| {
            if release.read(cx).dragging != Some(channel) { return; }
            release.update(cx, |p, _| p.dragging = None);
            if let Some(b) = released_bounds.get() { set_channel(&release, channel, from_pointer(b, e.position.x), cx); }
        };
        let measured = Rc::clone(&bounds);
        surface = surface.track_focus(&crate::accessibility::tab_target(&focus, true)).cursor_pointer()
            .focus_visible(|s| s.border_1().border_color(cx.theme().ring))
            .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                let Some(b) = measured.get() else { return; };
                focus.focus(w, cx);
                down.update(cx, |p, _| p.dragging = Some(channel));
                set_channel(&down, channel, from_pointer(b, e.position.x), cx);
                cx.stop_propagation();
            })
            .on_mouse_move(move |e, _, cx| {
                if !e.dragging() || moving.read(cx).dragging != Some(channel) { return; }
                if let Some(b) = bounds.get() { set_channel(&moving, channel, from_pointer(b, e.position.x), cx); }
            })
            .on_mouse_up(MouseButton::Left, release.clone())
            .on_mouse_up_out(MouseButton::Left, release)
            .on_key_down(move |e, _, cx| {
                let k = &e.keystroke;
                if k.modifiers.alt || k.modifiers.control || k.modifiers.platform { return; }
                if k.key == "escape" {
                    keys.update(cx, |p, cx| {
                        p.draft = None;
                        p.dragging = None;
                        cx.notify();
                    });
                    cx.stop_propagation();
                    return;
                }
                let Some(draft) = keys.read(cx).draft else { return; };
                let old = draft.channels[channel];
                let step = if k.modifiers.shift { 10 } else { 1 };
                let next = match k.key.as_str() {
                    "left" | "down" => old.saturating_sub(step),
                    "right" | "up" => old.saturating_add(step),
                    "home" => 0,
                    "end" => 255,
                    _ => return,
                };
                set_channel(&keys, channel, next, cx);
                cx.stop_propagation();
            });
        for (action, step) in [(AccessibleAction::Increment, 1), (AccessibleAction::Decrement, -1),
            (AccessibleAction::SetValue, 0)] {
            let state = state.clone();
            surface = surface.on_a11y_action(action, move |data, window, cx| {
                if !window.is_visible() || !window.is_window_active() { return; }
                let Some(draft) = state.read(cx).draft else { return; };
                let next = if step == 0 {
                    let Some(gpui_kit::accesskit::ActionData::NumericValue(n)) = data else { return; };
                    if !(0.0..=255.0).contains(n) { return; }
                    n.round() as u8
                } else {
                    draft.channels[channel].saturating_add_signed(step)
                };
                set_channel(&state, channel, next, cx);
            });
        }
    }
    div().flex().items_center().w_full().gap_2()
        .child(div().w(px(68.)).child(name)).child(surface)
        .child(div().w(px(36.)).child(value.to_string()))
}

impl RenderOnce for Picker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.key, cx, |_, cx| Palette {
            draft: None, dragging: None, focus: std::array::from_fn(|_| cx.focus_handle()),
        });
        let Some(draft) = state.read(cx).draft else {
            let mut tools = div().flex().flex_wrap().gap_2();
            for (target, label) in ["Pick text color", "Pick background color"].into_iter().enumerate() {
                let edit = state.clone();
                let channels = self.saved[target].to_be_bytes();
                tools = tools.child(Button::new(("work.caption.palette.open", target)).label(label)
                    .on_activate(self.busy, move |_, _, cx| edit.update(cx, |p, cx| {
                        p.draft = Some(Draft { target, channels });
                        p.dragging = None;
                        cx.notify();
                    })));
            }
            return tools;
        };
        let mut preview = self.saved;
        preview[draft.target] = u32::from_be_bytes(draft.channels);
        let field = [Field::Color, Field::Background][draft.target];
        let label = ["text color", "background color"][draft.target];
        let mut body = div().flex().flex_col().gap_1().w_full().max_w(px(520.))
            .child(format!("Preview {label} · {}", draft.hex()))
            .child(div().flex().flex_wrap().gap_1().children([0x20232b, 0xf1f2f4].map(|base| {
                div().bg(rgb(base)).p_2().child(div().px_2().py_1()
                    .bg(rgba(preview[1])).text_color(rgba(preview[0])).child(self.sample.clone()))
            })));
        for channel in 0..4 {
            body = body.child(slider(&state, draft, channel, self.busy, cx));
        }
        body = body.child("Drag or use the arrow keys. Hold Shift for steps of 10. Opacity ranges from 0 to 255.");
        let cancel = state.clone();
        body.child(div().flex().flex_wrap().gap_2()
            .child(Button::new("work.caption.palette.apply").label(format!("Apply {label}"))
                .on_activate(self.busy || preview == self.saved, move |_, _, cx| {
                    let Some(live) = state.read(cx).draft.filter(|d| d.target == draft.target) else { return; };
                    if u32::from_be_bytes(live.channels) == self.saved[live.target] { return; }
                    let _ = self.owner.update(cx, |v, cx| {
                        if !current(&v.work, &self.index) || !v.work.objects.as_ref()
                            .is_some_and(|p| p.cues.len() == 1 && p.cues[0] == self.id) { return; }
                        let action = Action::CaptionStyle { id: self.id.clone(), field, input: live.hex() };
                        v.work.apply_direct(v.saved.inputs.work_package(), DirectEdit::Manage(action),
                            "Caption color saved", cx);
                    });
                }))
            .child(Button::new("work.caption.palette.cancel").label("Cancel color change")
                .on_activate(self.busy, move |_, _, cx| cancel.update(cx, |p, cx| {
                    p.draft = None;
                    p.dragging = None;
                    cx.notify();
                }))))
    }
}
