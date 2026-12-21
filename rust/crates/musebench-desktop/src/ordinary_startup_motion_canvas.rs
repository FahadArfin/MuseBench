//! Edit the pose shown in the stopped Motion preview. Pointer motion only
//! redraws an outline. Release keys the changed axes in one saved revision.
use super::*;
use musebench_core::work::creative_edit::controls::animation::Geometry;
use std::{cell::Cell, rc::Rc, sync::atomic::{AtomicBool, Ordering}};

#[derive(Clone, Copy)]
struct Coord { x: f64, y: f64 }

impl Coord {
    fn rotate(self, layer: Geometry, degrees: f64) -> Self {
        let x = layer.x + layer.width / 2.;
        let y = layer.y + layer.height / 2.;
        let (sin, cos) = degrees.to_radians().sin_cos();
        Self {
            x: x + (self.x - x) * cos - (self.y - y) * sin,
            y: y + (self.x - x) * sin + (self.y - y) * cos,
        }
    }
    fn inside(self, layer: Geometry) -> bool {
        let local = self.rotate(layer, -layer.rotation);
        (layer.x..=layer.x + layer.width).contains(&local.x)
            && (layer.y..=layer.y + layer.height).contains(&local.y)
    }
    fn handle(self, g: Geometry, zoom: f64) -> Option<Mode> {
        let local = self.rotate(g, -g.rotation);
        let (x, y) = (local.x - g.x, local.y - g.y);
        let radius = 8. / zoom;
        if (x - g.width).abs() <= radius && (y - g.height).abs() <= radius {
            Some(Mode::Resize)
        } else if (x - g.width / 2.).abs() <= radius && (y + 18. / zoom).abs() <= radius {
            Some(Mode::Rotate)
        } else {
            None
        }
    }
    fn angle(self, g: Geometry) -> f64 {
        (self.y - g.y - g.height / 2.).atan2(self.x - g.x - g.width / 2.).to_degrees()
    }
}

fn coordinates(p: Point<Pixels>, bounds: Bounds<Pixels>, zoom: f64) -> Coord {
    Coord {
        x: f64::from(f32::from(p.x - bounds.origin.x)) / zoom,
        y: f64::from(f32::from(p.y - bounds.origin.y)) / zoom,
    }
}

#[derive(Clone, Copy)]
enum Mode { Move, Resize, Rotate }

pub(super) struct Gesture {
    mode: Mode,
    snap: bool,
    proportional: bool,
    layer: String,
    base: Geometry,
    start: Coord,
    now: Coord,
    tick: u32,
    zoom: f64,
    frame: Arc<AtomicBool>,
}
impl Gesture {
    fn active(&self, tick: u32, zoom: f64, frame: &Arc<AtomicBool>) -> bool {
        self.tick == tick && self.zoom == zoom && Arc::ptr_eq(frame, &self.frame)
            && frame.load(Ordering::Acquire)
    }
    fn result(&self) -> Geometry {
        let quantize = |v: f64, step: f64| {
            if self.snap { (v / step + 0.5).floor() * step } else { v }
        };
        let dx = quantize(self.now.x - self.start.x, 8.);
        let dy = quantize(self.now.y - self.start.y, 8.);
        let b = self.base;
        if self.now.x == self.start.x && self.now.y == self.start.y { return b; }
        match self.mode {
            Mode::Move => Geometry { x: b.x + dx, y: b.y + dy, ..b },
            Mode::Rotate => {
                let delta = quantize(self.now.angle(b) - self.start.angle(b), 15.);
                Geometry { rotation: b.rotation + delta, ..b }
            }
            Mode::Resize if b.width > 0. && b.height > 0. => {
                let sx = (b.width + dx).max(8.) / b.width;
                let sy = if self.proportional { sx } else { (b.height + dy).max(8.) / b.height };
                Geometry {
                    width: b.width * sx, height: b.height * sy,
                    scale_x: b.scale_x * sx, scale_y: b.scale_y * sy,
                    ..b
                }
            }
            Mode::Resize => b,
        }
    }
    fn change(&self) -> Option<Pose> {
        let g = self.result();
        let b = self.base;
        match self.mode {
            Mode::Move if g.x != b.x || g.y != b.y => Some(Pose::Position(g.x, g.y)),
            Mode::Resize if g.scale_x != b.scale_x || g.scale_y != b.scale_y => Some(Pose::Scale(g.scale_x, g.scale_y)),
            Mode::Rotate if g.rotation != b.rotation => Some(Pose::Rotation(g.rotation)),
            _ => None,
        }
    }
}

pub(in super::super) fn canvas_input(
    board: Stateful<Div>,
    controls: &Form,
    page: &Page,
    tick: u32,
    zoom: f64,
    focus: FocusHandle,
    active: Arc<AtomicBool>,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let index = &page.index;
    let Some(scene) = index.scenes.iter().find(|s| tick >= s.start && tick < s.start.saturating_add(s.duration))
        .or_else(|| index.scenes.iter().find(|s| tick == s.start.saturating_add(s.duration)))
    else { return board; };
    let local = tick - scene.start;
    let selected = controls.selection().map(|id| index.key(id).map_or(id, |k| k.node.as_str()));
    let selected_layer = index.layers.iter().find(|n| n.scene == scene.id && Some(n.id.as_str()) == selected);
    let pending = controls.gesture.as_ref().filter(|g| g.active(tick, zoom, &active));
    let outline = pending.map(Gesture::result).or_else(|| selected_layer?.geometry(local));
    let measured = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let record = measured.clone();
    let overlay = gpui_kit::canvas(
        move |bounds, _, _| record.set(Some(bounds)),
        move |bounds, _, window, _| {
            let Some(layer) = outline else { return; };
            let corner = |x, y| {
                let p = Coord { x: layer.x + x, y: layer.y + y }.rotate(layer, layer.rotation);
                point(bounds.origin.x + px((p.x * zoom) as f32), bounds.origin.y + px((p.y * zoom) as f32))
            };
            let mut path = PathBuilder::stroke(px(2.));
            path.move_to(corner(0., 0.));
            path.line_to(corner(layer.width, 0.));
            path.line_to(corner(layer.width, layer.height));
            path.line_to(corner(0., layer.height));
            path.line_to(corner(0., 0.));
            if let Ok(path) = path.build() { window.paint_path(path, rgb(0x8360ef)); }
            for (at, color) in [
                (corner(layer.width, layer.height), 0x8360ef),
                (corner(layer.width / 2., -18. / zoom), 0x147d84),
            ] {
                window.paint_quad(fill(
                    Bounds::new(point(at.x - px(6.), at.y - px(6.)), gpui_kit::size(px(12.), px(12.))),
                    rgb(color),
                ));
            }
        },
    ).absolute().left_0().top_0().size_full();

    let down = measured.clone();
    let move_bounds = measured.clone();
    let mouse_index = index.clone();
    let move_index = index.clone();
    let down_frame = active.clone();
    let move_frame = active.clone();
    let scene_id = scene.id.clone();
    let selected_id = selected_layer.map(|n| n.id.clone());
    let mut input = div().id("work.motion.pose").absolute().top_0().left_0().size_full()
        .role(Role::Group).aria_label("Motion layers. Drag to keyframe position, scale or rotation at this time.")
        .track_focus(&crate::accessibility::tab_target(&focus, true)).child(overlay)
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, win, cx| {
            if !down_frame.load(Ordering::Acquire) || !rail::current(v, &mouse_index) { return; }
            let Some(bounds) = down.get() else { return; };
            let start = coordinates(e.position, bounds, zoom);
            let Some(f) = form(v) else { return; };
            f.gesture = None;
            let handle = selected_id.as_ref().and_then(|id| {
                let g = outline?;
                Some((id, g, start.handle(g, zoom)?))
            });
            let Some((layer, base, mode)) = handle.or_else(|| {
                mouse_index.layers.iter().rev()
                    .filter(|n| n.scene == scene_id)
                    .find_map(|n| n.geometry(local).filter(|g| start.inside(*g)).map(|g| (&n.id, g, Mode::Move)))
            })
            else { return; };
            focus.focus(win, cx);
            f.gesture = Some(Gesture {
                mode, snap: f.snap, proportional: e.modifiers.shift,
                layer: layer.clone(), base, start, now: start, tick, zoom, frame: down_frame.clone(),
            });
            cx.stop_propagation();
            cx.notify();
        }))
        .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
            if !e.dragging() || !rail::current(v, &move_index) { return; }
            let Some(bounds) = move_bounds.get() else { return; };
            let Some(g) = form(v).and_then(|f| f.gesture.as_mut()) else { return; };
            if !g.active(tick, zoom, &move_frame) { return; }
            g.now = coordinates(e.position, bounds, zoom);
            g.proportional = e.modifiers.shift;
            cx.notify();
        }));
    let release_index = index.clone();
    let release_frame = active.clone();
    let release = move |v: &mut OrdinaryStartupView, e: &MouseUpEvent, win: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
        if !rail::current(v, &release_index) { return; }
        let Some(f) = form(v) else { return; };
        let Some(mut g) = f.gesture.take() else { return; };
        cx.notify();
        if !g.active(tick, zoom, &release_frame) { return; }
        let Some(bounds) = measured.get() else { return; };
        g.now = coordinates(e.position, bounds, zoom);
        g.proportional = e.modifiers.shift;
        let op = if let Some(pose) = g.change() {
            rail::Operation::Transform { tick: local, pose, easing: f.easing }
        } else {
            rail::Operation::Pick(local)
        };
        rail::jump(v, &release_index, &g.layer, op, win, cx);
    };
    let keyboard_index = index.clone();
    let layer_id = selected_layer.map(|n| n.id.clone());
    input = input.on_mouse_up(MouseButton::Left, cx.listener(release.clone()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(release))
        .on_key_down(cx.listener(move |v, event: &KeyDownEvent, win, cx| {
            if !active.load(Ordering::Acquire) || !rail::current(v, &keyboard_index) { return; }
            let key = &event.keystroke;
            if key.modifiers.control || key.modifiers.alt || key.modifiers.platform { return; }
            let Some(f) = form(v) else { return; };
            if key.key.as_str() == "escape" {
                if f.gesture.take().is_some() { cx.stop_propagation(); cx.notify(); }
                return;
            }
            if f.gesture.is_some() { return; }
            let (Some(id), Some(layer)) = (&layer_id, outline) else { return; };
            let step = if key.modifiers.shift { 10. } else { 1. };
            let (dx, dy) = match key.key.as_str() {
                "left" => (-step, 0.), "right" => (step, 0.),
                "up" => (0., -step), "down" => (0., step),
                _ => return,
            };
            cx.stop_propagation();
            let op = rail::Operation::Transform { tick: local, pose: Pose::Position(layer.x + dx, layer.y + dy), easing: f.easing };
            rail::jump(v, &keyboard_index, id, op, win, cx);
        }));
    board.child(input)
}

