//! Explicit, selected-clip-only transforms on a paused saved video frame.
//! The marker represents the project transform origin, never an estimated
//! content hit box. Crop, fit and all nonedited properties stay untouched.
use super::*;
use musebench_core::work::creative_edit::controls::timeline::{Clip, index::ClipIndex};
use std::{cell::Cell, rc::Rc, sync::atomic::{AtomicBool, Ordering}};

pub(super) fn tools(
    f: &Form, t: &Timeline, c: &Clip, preview: Option<u32>, busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let id = c.id.clone();
    let index = t.index.clone();
    let open = f.overlay_clip.as_deref() == Some(&id);
    let end = c.start.saturating_add(c.duration);
    let inside = preview.filter(|tick| *tick >= c.start && *tick < end);
    let target = inside.unwrap_or(c.start + c.duration / 2);
    let close = open && inside.is_some();
    let muted = t.track(&c.track).is_none_or(|track| track.muted);
    let edit = Button::new("work.video.position.enable").label(if close {
        "Finish positioning clip"
    } else {
        "Edit clip on preview"
    }).on_activate(busy || muted && !close, cx.listener(move |v, _, win, cx| {
        if !selected(v, &index, &id) { return; }
        let Some(f) = active(v) else { return; };
        f.gesture = None;
        f.overlay_clip = (!close).then(|| id.clone());
        if !close {
            range::seek_tick(v, &index, target, win, cx);
        }
        cx.notify();
    }));
    let id = c.id.clone();
    let index = t.index.clone();
    let center = Button::new("work.video.position.center").label("Center clip")
        .on_activate(busy || c.x == 0. && c.y == 0., cx.listener(move |v, _, _, cx| {
            if selected(v, &index, &id) {
                apply_rail_edit(v, &id, Some(Edit::Inspector(Setting::Position { x: 0., y: 0. })), cx);
            }
        }));
    let mut row = div().flex().flex_wrap().gap_2().child(edit).child(center);
    if muted {
        row = row.child("Unmute the track to edit its picture in the preview.");
    } else if open {
        row = row.child("Drag the paused frame to move the selected clip. Drag the green handle to scale or the orange handle to rotate. Hold Shift for 15° steps. Escape cancels the drag.")
            .child("Tab to the preview. Arrows move 1 pixel, Shift+arrows move 10. Use − and + to scale or [ and ] to rotate. Hold Shift for larger steps. For exact values, use Clip scale and Rotation (degrees).");
    }
    row
}

fn selected(v: &OrdinaryStartupView, index: &Arc<ClipIndex>, id: &str) -> bool {
    !v.work.busy && !v.work.fenced && !v.work.has_unsaved()
        && v.work.objects.as_ref().and_then(|p| p.active_clip()) == Some(id)
        && v.work.selected.as_ref().and_then(|(_, _, doc)| doc.controls.timeline.as_ref())
            .is_some_and(|t| Arc::ptr_eq(&t.index, index))
}

#[derive(Clone, Copy)]
enum Mode { Position, Scale, Rotation }

#[derive(Clone, Copy)]
struct Transform { x: f64, y: f64, rotation: f64, scale: f64 }
impl Transform {
    fn center(self, b: Bounds<Pixels>, zoom: f64) -> Point<Pixels> {
        point(b.origin.x + b.size.width / 2. + px((self.x * zoom) as f32),
            b.origin.y + b.size.height / 2. + px((self.y * zoom) as f32))
    }
    fn controls(self, b: Bounds<Pixels>, zoom: f64) -> [Point<Pixels>; 3] {
        let center = self.center(b, zoom);
        let (s, c) = self.rotation.to_radians().sin_cos();
        let radius = (48. * self.scale.sqrt()).clamp(26., 110.);
        [center,
            point(center.x + px((c * radius) as f32), center.y + px((s * radius) as f32)),
            point(center.x + px((s * radius) as f32), center.y - px((c * radius) as f32))]
    }
}
fn zoom(b: Bounds<Pixels>, size: (u32, u32)) -> f64 {
    (f64::from(f32::from(b.size.width)) / f64::from(size.0))
        .min(f64::from(f32::from(b.size.height)) / f64::from(size.1))
}
fn polar(p: Point<Pixels>, origin: Point<Pixels>) -> (f64, f64) {
    let x = f64::from(f32::from(p.x - origin.x));
    let y = f64::from(f32::from(p.y - origin.y));
    (x.hypot(y), y.atan2(x).to_degrees())
}

pub(super) struct Gesture {
    mode: Mode,
    base: Transform,
    start: Point<Pixels>,
    bounds: Bounds<Pixels>,
    zoom: f64,
    draft: Transform,
    frame: Arc<AtomicBool>,
}
impl Gesture {
    fn update(&mut self, position: Point<Pixels>, snap: bool) {
        let b = self.base;
        let center = b.center(self.bounds, self.zoom);
        let (distance, angle) = polar(position, center);
        let (from, degrees) = polar(self.start, center);
        self.draft = match self.mode {
            Mode::Position => Transform {
                x: (b.x + (f64::from(f32::from(position.x - self.start.x)) / self.zoom).round()).clamp(-32768., 32768.),
                y: (b.y + (f64::from(f32::from(position.y - self.start.y)) / self.zoom).round()).clamp(-32768., 32768.),
                ..b
            },
            Mode::Scale => Transform { scale: (b.scale * (distance / from.max(1.))).clamp(0.01, 20.), ..b },
            Mode::Rotation => {
                let delta = (angle - degrees + 180.).rem_euclid(360.) - 180.;
                let delta = if snap { (delta / 15.).round() * 15. } else { delta };
                Transform { rotation: (b.rotation + delta).clamp(-3600., 3600.), ..b }
            }
        };
    }
    fn edit(&self) -> Option<Edit> {
        let t = self.draft;
        match self.mode {
            Mode::Position if t.x != self.base.x || t.y != self.base.y => Some(Edit::Inspector(Setting::Position { x: t.x, y: t.y })),
            Mode::Scale if t.scale != self.base.scale => Some(Edit::Scale(t.scale)),
            Mode::Rotation if t.rotation != self.base.rotation => Some(Edit::Rotation(t.rotation)),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct Target {
    frame: Arc<AtomicBool>,
    index: Arc<ClipIndex>,
    id: String,
}
impl Target {
    fn current(&self, v: &OrdinaryStartupView) -> bool {
        self.frame.load(Ordering::Acquire) && selected(v, &self.index, &self.id)
            && v.work.objects.as_ref().and_then(|p| p.timeline.as_ref())
                .is_some_and(|f| f.overlay_clip.as_ref() == Some(&self.id))
    }
}

pub(in super::super) fn video_input(
    board: Stateful<Div>, f: &Form, timeline: &Timeline, tick: u32,
    focus: FocusHandle, frame: Arc<AtomicBool>, cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let Some(c) = f.overlay_clip.as_deref().and_then(|id| timeline.clip(id)) else { return board; };
    if f.clip.as_ref() != Some(&c.id) || c.kind == "audio" || !timeline.group_editable(&c.id)
        || timeline.track(&c.track).is_none_or(|t| t.muted)
        || tick < c.start || tick >= c.start.saturating_add(c.duration) { return board; }
    let size = timeline.size;
    let target = Target { frame, index: timeline.index.clone(), id: c.id.clone() };
    let base = Transform { x: c.x, y: c.y, rotation: c.rotation, scale: c.scale };
    let draft = f.gesture.as_ref().filter(|g| Arc::ptr_eq(&g.frame, &target.frame))
        .map(|g| g.draft).unwrap_or(base);
    let measured = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let layout = measured.clone();
    let overlay = gpui_kit::canvas(move |b, _, _| layout.set(Some(b)), move |b, _, win, _| {
        let [center, scale, rotation] = draft.controls(b, zoom(b, size));
        let mut path = PathBuilder::stroke(px(2.));
        path.move_to(scale);
        path.line_to(center);
        path.line_to(rotation);
        if let Ok(line) = path.build() { win.paint_path(line, rgb(0xaecbfa)); }
        for (p, color) in [(center, 0x6295ff), (scale, 0x29d6ae), (rotation, 0xffa15d)] {
            win.paint_quad(fill(Bounds::new(point(p.x - px(6.), p.y - px(6.)), gpui_kit::size(px(12.), px(12.))), rgb(color)));
        }
    }).absolute().top_0().left_0().size_full();
    let down = target.clone();
    let moving = target.clone();
    let release_target = target.clone();
    let read = measured.clone();
    let release = move |v: &mut OrdinaryStartupView, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
        if !release_target.current(v) { return; }
        let Some(mut g) = active(v).and_then(|f| f.gesture.take()) else { return; };
        cx.notify();
        if !Arc::ptr_eq(&g.frame, &release_target.frame) || read.get() != Some(g.bounds) { return; }
        g.update(e.position, e.modifiers.shift);
        apply_rail_edit(v, &release_target.id, g.edit(), cx);
    };
    let help = format!("{} · X {:.1} · Y {:.1} · {:.2}× · {:.1}°", c.label, draft.x, draft.y, draft.scale, draft.rotation);
    let input = div().id("work.video.transform").absolute().top_0().left_0().size_full().overflow_hidden()
        .role(Role::Group).aria_label(format!("Video transform. {help}"))
        .track_focus(&crate::accessibility::tab_target(&focus, true)).child(overlay)
        .child(div().absolute().bottom_0().left_0().bg(rgb(0x172032)).text_color(rgb(0xffffff)).p_1().child(help))
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, win, cx| {
            if !down.current(v) { return; }
            let Some(bounds) = measured.get() else { return; };
            let z = zoom(bounds, size);
            if !z.is_finite() || z <= 0. { return; }
            let [_, scale, rotation] = base.controls(bounds, z);
            let mode = if polar(e.position, scale).0 <= 11. { Mode::Scale }
                else if polar(e.position, rotation).0 <= 11. { Mode::Rotation }
                else { Mode::Position };
            let Some(f) = active(v) else { return; };
            f.gesture = Some(Gesture {
                base, draft: base, start: e.position, zoom: z, bounds, mode, frame: down.frame.clone(),
            });
            focus.focus(win, cx);
            cx.stop_propagation();
            cx.notify();
        }))
        .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
            if !e.dragging() || !moving.current(v) { return; }
            let Some(g) = active(v).and_then(|f| f.gesture.as_mut()) else { return; };
            if !Arc::ptr_eq(&g.frame, &moving.frame) { return; }
            g.update(e.position, e.modifiers.shift);
            cx.notify();
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(release.clone()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(release))
        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
            if !target.current(v) { return; }
            let k = &e.keystroke;
            if k.modifiers.control || k.modifiers.platform || k.modifiers.alt { return; }
            let Some(f) = active(v) else { return; };
            if k.key.as_str() == "escape" {
                if f.gesture.take().is_none() { f.overlay_clip = None; }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if f.gesture.is_some() { return; }
            let Some(edit) = keyboard_edit(base, &k.key, k.modifiers.shift) else { return; };
            cx.stop_propagation();
            apply_rail_edit(v, &target.id, Some(edit), cx);
        }));
    board.child(input)
}


fn keyboard_edit(base: Transform, key: &str, shift: bool) -> Option<Edit> {
    let n = if shift { 10. } else { 1. };
    let (dx, dy) = match key {
        "left" => (-n, 0.),
        "right" => (n, 0.),
        "up" => (0., -n),
        "down" => (0., n),
        "-" | "_" | "=" | "+" => {
            let delta = if matches!(key, "-" | "_") { -n } else { n };
            let scale = (base.scale + delta / 100.).clamp(0.01, 20.);
            return (scale != base.scale).then_some(Edit::Scale(scale));
        }
        "[" | "{" | "]" | "}" => {
            let step = if shift { 15. } else { 1. };
            let delta = if matches!(key, "[" | "{") { -step } else { step };
            let rotation = (base.rotation + delta).clamp(-3600., 3600.);
            return (rotation != base.rotation).then_some(Edit::Rotation(rotation));
        }
        _ => return None,
    };
    let x = (base.x + dx).clamp(-32768., 32768.);
    let y = (base.y + dy).clamp(-32768., 32768.);
    (x != base.x || y != base.y).then_some(Edit::Inspector(Setting::Position { x, y }))
}
