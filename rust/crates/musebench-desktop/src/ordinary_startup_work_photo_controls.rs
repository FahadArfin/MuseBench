//! Pointer controls and keyboard equivalents for the existing percentage and tone inputs.
use super::*;
use gpui_kit::component::ActiveTheme;
use std::{cell::Cell, rc::Rc};

type Measured = Rc<Cell<Option<Bounds<Pixels>>>>;

#[derive(Clone, Copy)]
pub(super) struct Gesture {
    field: usize,
    bounds: Bounds<Pixels>,
    start: Point<Pixels>,
    crop: Crop,
    handle: [i8; 2],
}

pub(super) fn write(
    view: &mut OrdinaryStartupView,
    token: &Token,
    start: usize,
    values: &[f64],
    window: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let Some(draft) = current(view, token) else { return };
    let Some(inputs) = draft.inputs.get(start..start + values.len()) else { return };
    if inputs.iter().any(|input| input.update(cx, |i, cx| i.marked_text_range(window, cx).is_some())) {
        return;
    }
    for (input, value) in inputs.iter().zip(values) {
        if input.read(cx).value().parse::<f64>().ok() != Some(*value) {
            input.update(cx, |i, cx| i.set_value(value.to_string(), window, cx));
        }
    }
    refresh(view, cx);
    cx.notify();
}

fn edges(b: Bounds<Pixels>, crop: Crop) -> [f32; 4] {
    let [x, y, w, h] = crop.0;
    let (width, height) = (f32::from(b.size.width), f32::from(b.size.height));
    [x as f32 * width / 100., y as f32 * height / 100.,
        ((x + w) as f32 * width / 100.).min(width),
        ((y + h) as f32 * height / 100.).min(height)]
}

fn hit(bounds: Bounds<Pixels>, p: Point<Pixels>, crop: Crop) -> Option<[i8; 2]> {
    let [left, top, right, bottom] = edges(bounds, crop);
    let (x, y) = (f32::from(p.x - bounds.left()), f32::from(p.y - bounds.top()));
    if x < left - 9. || x > right + 9. || y < top - 9. || y > bottom + 9. {
        return None;
    }
    let edge = |v: f32, a: f32, b: f32| {
        let tolerance = ((b - a) * 0.25).clamp(2., 9.);
        if (v - a).abs() <= tolerance { -1 }
        else if (v - b).abs() <= tolerance { 1 }
        else { 0 }
    };
    Some([edge(x, left, right), edge(y, top, bottom)])
}

fn minimum(field: usize) -> f64 {
    if field == 4 { -1. } else { 0. }
}

fn drag(
    view: &mut OrdinaryStartupView,
    token: &Token,
    field: usize,
    p: Point<Pixels>,
    release: bool,
    window: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let Some(editor) = current(view, token).and_then(|d| d.photo.as_mut()) else { return };
    let Some(g) = editor.gesture.filter(|g| g.field == field) else { return };
    if release {
        editor.gesture = None;
    }
    let (w, h) = (f32::from(g.bounds.size.width), f32::from(g.bounds.size.height));
    if w <= 0. || h <= 0. {
        return;
    }
    if field == 0 {
        let dx = f64::from(f32::from(p.x - g.start.x) / w) * 100.;
        let dy = f64::from(f32::from(p.y - g.start.y) / h) * 100.;
        let next = g.crop.drag(g.handle, [dx, dy]);
        write(view, token, 0, &next.0, window, cx);
    } else {
        let x = f32::from(p.x - g.bounds.left()) - 7.;
        let fraction = (x / (w - 14.).max(1.)).clamp(0., 1.);
        let step = (f64::from(fraction) * 40.).round();
        write(view, token, field, &[(minimum(field) * 20. + step) / 20.], window, cx);
    }
}

fn key(
    view: &mut OrdinaryStartupView,
    token: &Token,
    field: usize,
    e: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let k = &e.keystroke;
    if k.modifiers.control || k.modifiers.alt || k.modifiers.platform { return; }
    let Some(draft) = current(view, token) else { return };
    let amount = if k.modifiers.shift { 10. } else { 1. };
    if field == 0 {
        let Some(s) = settings(draft, cx) else { return };
        let mut crop = Crop::FULL;
        crop.0.copy_from_slice(&s.numbers[..4]);
        let next = match k.key.as_str() {
            "left" => crop.drag([0, 0], [-amount, 0.]),
            "right" => crop.drag([0, 0], [amount, 0.]),
            "up" => crop.drag([0, 0], [0., -amount]),
            "down" => crop.drag([0, 0], [0., amount]),
            "home" => Crop::FULL,
            _ => return,
        };
        write(view, token, 0, &next.0, window, cx);
    } else {
        let min = minimum(field);
        let value = draft.inputs[field].read(cx).value().parse::<f64>()
            .ok().filter(|v| v.is_finite()).unwrap_or(min + 1.);
        let next = match k.key.as_str() {
            "left" | "down" => (value * 20. - amount).round() / 20.,
            "right" | "up" => (value * 20. + amount).round() / 20.,
            "home" => min,
            "end" => min + 2.,
            _ => return,
        };
        write(view, token, field, &[next.clamp(min, min + 2.)], window, cx);
    }
    cx.stop_propagation();
}

impl Editor {
    fn interactive(
        &self,
        surface: Stateful<Div>,
        field: usize,
        bounds: Measured,
        disabled: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Stateful<Div> {
        if disabled { return surface; }
        let focus = self.focus[field.saturating_sub(3)].clone();
        let down = self.active.clone();
        let moving = down.clone();
        let up = down.clone();
        let keys = down.clone();
        let release = move |view: &mut OrdinaryStartupView, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
            drag(view, &up, field, e.position, true, w, cx);
        };
        surface.track_focus(&crate::accessibility::tab_target(&focus, true)).cursor_pointer()
            .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
            .on_mouse_down(MouseButton::Left, cx.listener(move |view, e: &MouseDownEvent, w, cx| {
                let Some(draft) = current(view, &down) else { return };
                let Some(b) = bounds.get() else { return };
                let mut crop = Crop::FULL;
                let mut handle = [0, 0];
                if field == 0 {
                    let Some(s) = settings(draft, cx) else { return };
                    crop.0.copy_from_slice(&s.numbers[..4]);
                    let Some(edge) = hit(b, e.position, crop) else { return };
                    handle = edge;
                }
                let Some(editor) = draft.photo.as_mut() else { return };
                editor.gesture = Some(Gesture { field, bounds: b, start: e.position, crop, handle });
                focus.focus(w, cx);
                if field != 0 { drag(view, &down, field, e.position, false, w, cx); }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_move(cx.listener(move |view, e: &MouseMoveEvent, w, cx| {
                if e.dragging() { drag(view, &moving, field, e.position, false, w, cx); }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release.clone()))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
            .on_key_down(cx.listener(move |view, e: &KeyDownEvent, w, cx| key(view, &keys, field, e, w, cx)))
    }

    pub(super) fn crop_surface(
        &self, preview: &Preview, crop: Crop, disabled: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Stateful<Div> {
        let bounds = Rc::new(Cell::new(None));
        let measured = bounds.clone();
        let overlay = gpui_kit::canvas(move |b, _, _| measured.set(Some(b)), move |b, _, window, _| {
            let [l, t, r, d] = edges(b, crop);
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let mut rect = |x: f32, y: f32, width: f32, height: f32, color: u32| {
                if width <= 0. || height <= 0. { return; }
                window.paint_quad(fill(Bounds::new(point(b.left() + px(x), b.top() + px(y)),
                    gpui_kit::size(px(width), px(height))), rgba(color)));
            };
            for (x, y, width, height) in [(0., 0., w, t), (0., d, w, h-d), (0., t, l, d-t), (r, t, w-r, d-t)] {
                rect(x, y, width, height, 0x101622a8);
            }
            for f in [0., 1./3., 2./3., 1.] {
                let edge = f == 0. || f == 1.;
                let line = if edge { 2. } else { 1. };
                let color = if edge { 0xffffffff } else { 0xffffff8a };
                rect(l + (r-l-line)*f, t, line, d-t, color);
                rect(l, t + (d-t-line)*f, r-l, line, color);
            }
            for x in [l, (l+r)/2., r] {
                for y in [t, (t+d)/2., d] {
                    if x != l && x != r && y != t && y != d { continue; }
                    rect(x-5., y-5., 10., 10., 0x172244ff);
                    rect(x-4., y-4., 8., 8., 0xffffffff);
                }
            }
        }).absolute().top_0().left_0().size_full();
        let surface = picture(&preview.original, cx).id("work.photo.crop")
            .role(Role::Group).aria_label("Crop original image. Arrows move the crop. Home selects the full image.")
            .child(overlay);
        self.interactive(surface, 0, bounds, disabled, cx)
    }

    pub(super) fn slider(
        &self, field: usize, value: Option<f64>, disabled: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let min = minimum(field);
        let name = IMAGE_FIELDS[field];
        let label = value.map_or_else(|| format!("{name} · Enter a number"), |v| format!("{name} · {v:.2}"));
        let fraction = ((value.unwrap_or(min + 1.) - min) / 2.).clamp(0., 1.) as f32;
        let bounds = Rc::new(Cell::new(None));
        let measured = bounds.clone();
        let bar = gpui_kit::canvas(move |b, _, _| measured.set(Some(b)), move |b, _, window, _| {
            let w = (f32::from(b.size.width) - 14.).max(1.);
            let x = b.left() + px(7.);
            let y = b.top() + b.size.height / 2.;
            let pos = x + px(w * fraction);
            window.paint_quad(fill(Bounds::new(point(x, y-px(2.)), gpui_kit::size(px(w), px(4.))), rgb(0x8794ac)));
            window.paint_quad(fill(Bounds::new(point(x, y-px(2.)), gpui_kit::size(px(w*fraction), px(4.))), rgb(0x7364e8)));
            window.paint_quad(fill(Bounds::new(point(x+px(w/2.), y-px(5.)), gpui_kit::size(px(1.), px(10.))), rgb(0x8794ac)));
            window.paint_quad(fill(Bounds::new(point(pos-px(6.), y-px(7.)), gpui_kit::size(px(12.), px(14.))), rgb(0x5945d7)));
        }).size_full();
        let surface = div().id(("work.photo.slider", field)).h(px(28.)).flex_1().min_w_0()
            .role(Role::Slider).aria_label(format!("{name}. Range {min} to {}. Step 0.05.", min + 2.))
            .aria_value(value.map_or_else(|| "Invalid number".to_owned(), |v| v.to_string()))
            .aria_orientation(gpui_kit::accesskit::Orientation::Horizontal)
            .aria_min_numeric_value(min).aria_max_numeric_value(min + 2.)
            .aria_numeric_value_step(0.05)
            .child(bar);
        let mut surface = if let Some(n) = value.filter(|n| (min..=min + 2.).contains(n)) {
            surface.aria_numeric_value(n)
        } else { surface };
        if disabled {
            surface = surface.a11y_synthetic_children(|builder| builder.parent_node().set_disabled());
        } else {
            for (action, step) in [(AccessibleAction::Increment, 1.), (AccessibleAction::Decrement, -1.), (AccessibleAction::SetValue, 0.)] {
                let view = cx.weak_entity();
                let token = self.active.clone();
                surface = surface.on_a11y_action(action, move |data, window, cx| {
                    if !window.is_visible() || !window.is_window_active() { return; }
                    let _ = view.update(cx, |v, cx| {
                        let Some(draft) = current(v, &token) else { return };
                        if draft.photo.as_ref().is_none_or(|p| p.gesture.is_some()) { return; }
                        let next = if step == 0. {
                            let Some(gpui_kit::accesskit::ActionData::NumericValue(n)) = data else { return };
                            if !(min..=min + 2.).contains(n) { return; }
                            (*n * 20.).round() / 20.
                        } else {
                            let v = draft.inputs[field].read(cx).value().parse::<f64>().ok()
                                .filter(|x| x.is_finite()).unwrap_or(min + 1.);
                            ((v * 20. + step).round() / 20.).clamp(min, min + 2.)
                        };
                        write(v, &token, field, &[next], window, cx);
                    });
                });
            }
        }
        div().flex().gap_2().items_center().max_w(px(720.)).w_full()
            .child(div().w(px(145.)).child(label))
            .child(self.interactive(surface, field, bounds, disabled, cx))
    }

    pub(super) fn crop_presets(
        &self, source: &pixels::Source, crop: Crop, disabled: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut row = div().flex().flex_wrap().gap_2();
        let ratio = source.width as f64 / source.height as f64;
        for (index, (label, next)) in [
            ("Full image", Crop::FULL),
            ("Match frame", crop.match_frame(source.frame)),
            ("Square", crop.aspect(ratio, 1.)),
            ("Portrait 4:5", crop.aspect(ratio, 0.8)),
            ("Wide 16:9", crop.aspect(ratio, 16./9.)),
        ].into_iter().enumerate() {
            let token = self.active.clone();
            row = row.child(Button::new(("work.photo.crop.preset", index)).label(label)
                .on_activate(disabled, cx.listener(move |v, _, w, cx| write(v, &token, 0, &next.0, w, cx))));
        }
        row
    }

    pub(super) fn color_presets(&self, disabled: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut row = div().flex().flex_wrap().gap_2();
        for (index, (label, values)) in [
            ("Reset color", [0., 1., 1.]),
            ("Black and white", [0., 1., 0.]),
            ("Vivid", [0.05, 1.1, 1.25]),
            ("Soft", [0.05, 0.9, 0.85]),
        ].into_iter().enumerate() {
            let token = self.active.clone();
            row = row.child(Button::new(("work.photo.tone.preset", index)).label(label)
                .on_activate(disabled, cx.listener(move |v, _, w, cx| write(v, &token, 4, &values, w, cx))));
        }
        row
    }
}

// The preview normally fits within 360 by 280 pixels. Defend the paint loop
// against nonfinite or unexpectedly huge layout bounds without casting them to i32.
fn checker_cells(size: f32) -> usize {
    if !size.is_finite() || size <= 0.0 { return 0; }
    (size.min(4096.0) / 12.0).ceil() as usize
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn checker_cell_count_handles_extreme_layout_bounds() {
    assert_eq!(checker_cells(0.0), 0);
    assert_eq!(checker_cells(-1.0), 0);
    assert_eq!(checker_cells(f32::NAN), 0);
    assert_eq!(checker_cells(f32::INFINITY), 0);
    assert_eq!(checker_cells(12.1), 2);
    assert_eq!(checker_cells(f32::MAX), 342);
}

pub(super) fn picture(texture: &Texture, cx: &Context<OrdinaryStartupView>) -> Div {
    let image = texture.read(cx).clone();
    let dimensions = image.size(0);
    let ratio = dimensions.width.0 as f32 / dimensions.height.0.max(1) as f32;
    let background = gpui_kit::canvas(|_, _, _| (), |b, _, window, _| {
        let width = f32::from(b.size.width);
        let height = f32::from(b.size.height);
        for row in 0..checker_cells(height) {
            for col in (row % 2..checker_cells(width)).step_by(2) {
                let at = point(b.left() + px(12. * col as f32), b.top() + px(12. * row as f32));
                window.paint_quad(fill(Bounds::new(at, gpui_kit::size(px(12.), px(12.))).intersect(&b), rgb(0xdce0e8)));
            }
        }
    }).absolute().top_0().left_0().size_full();
    div().relative().w_full().max_w(px((ratio * 280.).min(360.))).aspect_ratio(ratio)
        .flex_shrink_0().overflow_hidden().bg(rgb(0xffffff))
        .child(background)
        .child(img(image).size_full().object_fit(ObjectFit::Contain))
}
