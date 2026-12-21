use super::*;
use musebench_core::work::creative_edit::controls::{
    layout::{BoardLayer, Boards, LayerTransfer, SelectedLayers, SelectionAction, TransformSelection},
    Action,
};
use std::{cell::Cell, collections::BTreeSet, rc::Rc};

#[path = "ordinary_startup_work_layer_clipboard.rs"]
mod transfer;

fn trace(message: std::fmt::Arguments<'_>) {
    if std::env::var_os("MUSEBENCH_WORK_CANVAS_DIAGNOSTIC").is_some_and(|v| v == "1") {
        eprintln!("work-canvas: {message}");
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Move,
    Resize,
    Rotate,
    Marquee,
}
#[derive(Clone, Copy)]
struct Position {
    x: f64,
    y: f64,
}
impl Position {
    fn rotated(self, center: Self, degrees: f64) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (x, y) = (self.x - center.x, self.y - center.y);
        Self {
            x: center.x + x * cos - y * sin,
            y: center.y + x * sin + y * cos,
        }
    }
    fn angle(self, center: Self) -> f64 {
        (self.y - center.y).atan2(self.x - center.x).to_degrees()
    }
}
#[derive(Clone, Copy)]
struct BoxGeometry {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    angle: f64,
}
impl From<&BoardLayer> for BoxGeometry {
    fn from(n: &BoardLayer) -> Self {
        Self {
            x: n.x,
            y: n.y,
            w: n.width,
            h: n.height,
            angle: n.rotation,
        }
    }
}
impl BoxGeometry {
    fn center(self) -> Position {
        Position {
            x: self.x + self.w / 2.,
            y: self.y + self.h / 2.,
        }
    }
    fn local(self, p: Position) -> Position {
        let q = p.rotated(self.center(), -self.angle);
        Position {
            x: q.x - self.x,
            y: q.y - self.y,
        }
    }
    fn world(self, x: f64, y: f64) -> Position {
        Position {
            x: self.x + x,
            y: self.y + y,
        }
        .rotated(self.center(), self.angle)
    }
    fn between(a: Position, b: Position) -> Self {
        Self {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            w: (a.x - b.x).abs(),
            h: (a.y - b.y).abs(),
            angle: 0.,
        }
    }
    /// Separating axes for an axis-aligned marquee and a rotated layer.
    /// Testing just their outer bounds selects empty corners of tilted layers.
    fn intersects(self, marquee: Self) -> bool {
        let (s, c) = self.angle.to_radians().sin_cos();
        let dx = (self.center().x - marquee.center().x) * 2.;
        let dy = (self.center().y - marquee.center().y) * 2.;
        dx.abs() <= marquee.w + self.w * c.abs() + self.h * s.abs()
            && dy.abs() <= marquee.h + self.w * s.abs() + self.h * c.abs()
            && (dx * c + dy * s).abs() <= self.w + marquee.w * c.abs() + marquee.h * s.abs()
            && (dy * c - dx * s).abs() <= self.h + marquee.w * s.abs() + marquee.h * c.abs()
    }
    fn handles(self, zoom: f64) -> [(Mode, f64, f64, f64); 2] {
        // Keep the artwork in document coordinates and the controls usable at 10% zoom.
        [
            (Mode::Resize, self.w, self.h, (12. * zoom).max(9.) / zoom),
            (
                Mode::Rotate,
                self.w / 2.,
                -(15. * zoom).max(9.) / zoom,
                (18. * zoom).max(12.) / zoom,
            ),
        ]
    }
    fn handle_hit(self, p: Position, zoom: f64) -> Option<Mode> {
        let p = self.local(p);
        self.handles(zoom)
            .into_iter()
            .find_map(|(mode, x, y, size)| {
                ((p.x - x).abs() <= size / 2. && (p.y - y).abs() <= size / 2.).then_some(mode)
            })
    }
    fn contains(self, p: Position) -> bool {
        let p = self.local(p);
        p.x >= 0. && p.y >= 0. && p.x <= self.w && p.y <= self.h
    }
}
pub(super) struct Gesture {
    active: Arc<AtomicBool>,
    rendering: bool,
    last_request: Option<TransformSelection>,
    pub(super) image: Option<Entity<Arc<RenderImage>>>,
    start: Position,
    current: Position,
    bounds: BoxGeometry,
    ids: Vec<String>,
    mode: Mode,
    proportional: bool,
    snap: bool,
}
impl Drop for Gesture {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}

impl Gesture {
    fn marquee_ids(&self, boards: &Boards, zoom: f64) -> Vec<String> {
        let rect = BoxGeometry::between(self.start, self.current);
        let mut ids = self.ids.clone();
        if rect.w.max(rect.h) * zoom < 2. {
            return ids;
        }
        let mut selected: BTreeSet<_> = self.ids.iter().map(String::as_str).collect();
        let mut groups = BTreeSet::new();
        for n in &boards.hit_layers {
            if !n.hidden && !n.locked && BoxGeometry::from(n).intersects(rect) {
                selected.insert(n.id.as_str());
                if let Some(group) = &n.group_id {
                    groups.insert(group);
                }
            }
        }
        let original: BTreeSet<_> = self.ids.iter().collect();
        for n in &boards.hit_layers {
            if !n.hidden
                && !n.locked
                && !original.contains(&n.id)
                && (selected.contains(n.id.as_str())
                    || n.group_id.as_ref().is_some_and(|id| groups.contains(id)))
            {
                ids.push(n.id.clone());
            }
        }
        ids
    }

    fn change(&self, surface: &str) -> TransformSelection {
        let quant = |v: f64, step: f64| {
            if self.snap {
                (v / step + 0.5).floor() * step
            } else {
                v
            }
        };
        let dx = quant(self.current.x - self.start.x, 8.);
        let dy = quant(self.current.y - self.start.y, 8.);
        let mut t = TransformSelection {
            surface: surface.to_owned(),
            ids: self.ids.clone(),
            dx: 0.,
            dy: 0.,
            scale_x: 1.,
            scale_y: 1.,
            rotation: 0.,
        };
        match self.mode {
            Mode::Marquee => {}
            Mode::Move => {
                t.dx = dx;
                t.dy = dy;
            }
            Mode::Rotate => {
                let center = self.bounds.center();
                t.rotation = quant(self.current.angle(center) - self.start.angle(center), 15.);
            }
            Mode::Resize => {
                t.scale_x = (self.bounds.w + dx).max(self.bounds.w.min(8.)) / self.bounds.w;
                t.scale_y = if self.proportional {
                    t.scale_x
                } else {
                    (self.bounds.h + dy).max(self.bounds.h.min(8.)) / self.bounds.h
                };
            }
        }
        t
    }
    fn preview(&self, mut b: BoxGeometry, t: &TransformSelection) -> BoxGeometry {
        let center = b.center().rotated(self.bounds.center(), t.rotation);
        b.x = self.bounds.x + (center.x - b.w / 2. - self.bounds.x) * t.scale_x + t.dx;
        b.y = self.bounds.y + (center.y - b.h / 2. - self.bounds.y) * t.scale_y + t.dy;
        b.w *= t.scale_x;
        b.h *= t.scale_y;
        b.angle += t.rotation;
        b
    }
}
// Coalesce pointer moves while rendering. Each draft starts from the same saved revision.
// Drag previews run on the background executor. Never wait indefinitely for
// the library owner after the gesture is cancelled or superseded.
fn drag_owner_until<'a, T>(owner: &'a std::sync::Mutex<T>, active: &impl Fn() -> bool,
    deadline: std::time::Instant) -> Option<std::sync::MutexGuard<'a, T>>
{
    loop {
        if !active() || std::time::Instant::now() >= deadline { return None; }
        match owner.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return None,
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(
                std::time::Duration::from_millis(10).min(deadline.saturating_duration_since(std::time::Instant::now()))
            ),
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn drag_owner_wait_honors_deadline_and_cancel() {
    let owner = std::sync::Mutex::new(());
    let held = owner.lock().unwrap();
    let now = std::time::Instant::now();
    assert!(drag_owner_until(&owner, &|| true, now).is_none());
    assert!(drag_owner_until(&owner, &|| false, now + std::time::Duration::from_secs(1)).is_none());
    drop(held);
    assert!(drag_owner_until(&owner, &|| true, now + std::time::Duration::from_secs(1)).is_some());
}

fn render_drag(view: &mut OrdinaryStartupView, cx: &mut Context<OrdinaryStartupView>) {
    let Some(frame) = view.work.visual.as_mut() else {
        return;
    };
    let Target::Surface {
        id,
        original_images,
    } = &frame.target
    else {
        return;
    };
    let Some(gesture) = frame.gesture.as_mut() else {
        return;
    };
    if gesture.mode == Mode::Marquee {
        return;
    }
    let change = gesture.change(id);
    if gesture.rendering || gesture.last_request.as_ref() == Some(&change) {
        return;
    }
    gesture.rendering = true;
    gesture.last_request = Some(change.clone());
    let surface = id.clone();
    let original = *original_images;
    let item = frame.item.clone();
    let revision = frame.revision;
    let token = gesture.active.clone();
    let worker_token = token.clone();
    let owner = view.work.owner.clone();
    let package = view.saved.inputs.work_package();
    let renderer = cx.svg_renderer();
    let pending = VisualJob::begin(&view.work);
    let task = cx.background_executor().spawn(async move {
        let _pending = pending;
        let current = || worker_token.load(Ordering::Acquire);
        if !current() {
            return Err(WorkSaveError::Rejected);
        }
        let guard = drag_owner_until(&owner, &current, std::time::Instant::now() + std::time::Duration::from_secs(3))
            .ok_or(WorkSaveError::Rejected)?;
        let library = guard.as_ref().ok_or(WorkSaveError::Rejected)?;
        let bytes = library.preview_saved_scene(
            &package,
            &item,
            revision,
            &surface,
            current,
            |saved, id| {
                crate::work_document_export::scene_with_transform(
                    saved,
                    id,
                    original,
                    Some(&change),
                    &current,
                )
                .map_err(|_| WorkSaveError::Compatibility)
            },
        )?;
        drop(guard);
        if !current() {
            return Err(WorkSaveError::Rejected);
        }
        Image::from_bytes(ImageFormat::Png, bytes)
            .to_image_data(renderer)
            .map_err(|_| WorkSaveError::Compatibility)
    });
    cx.spawn(async move |this, cx| {
        let rendered = task.await;
        let _ = this.update(cx, |view, cx| {
            let Some(g) = view
                .work
                .visual
                .as_mut()
                .and_then(|f| f.gesture.as_mut())
                .filter(|g| Arc::ptr_eq(&g.active, &token))
            else {
                return;
            };
            g.rendering = false;
            match rendered {
                Ok(image) => {
                    g.image = Some(cx.new(|cx: &mut Context<Arc<RenderImage>>| {
                        cx.on_release(|image, cx| cx.drop_image(image.clone(), None))
                            .detach();
                        image
                    }));
                }
                Err(_) => {
                    view.work.notice = Some("The drag preview could not be rendered. Cancel the gesture or try moving again.".into());
                }
            }
            render_drag(view, cx);
            cx.notify();
        });
    })
    .detach();
}

fn selection_bounds(layers: &[BoardLayer], ids: &[String]) -> Option<BoxGeometry> {
    let ids: std::collections::BTreeSet<_> = ids.iter().collect();
    let mut chosen = layers.iter().filter(|n| !n.locked && ids.contains(&n.id));
    let first = chosen.next()?;
    let (mut x, mut y, mut right, mut bottom) = (
        first.x,
        first.y,
        first.x + first.width,
        first.y + first.height,
    );
    for n in chosen {
        x = x.min(n.x);
        y = y.min(n.y);
        right = right.max(n.x + n.width);
        bottom = bottom.max(n.y + n.height);
    }
    Some(BoxGeometry {
        x,
        y,
        w: right - x,
        h: bottom - y,
        angle: 0.,
    })
}
pub(super) fn keyboard_hint(layers: &[BoardLayer], ids: &[String]) -> String {
    let mut hint = match selection_bounds(layers, ids) {
        Some(b) => format!("Unlocked selection · {:.1} × {:.1} px · ", b.w, b.h),
        None => String::new(),
    };
    hint.push_str("Arrows move · Ctrl+Left/Right adjusts width · Ctrl+Up/Down adjusts height · Shift steps by 10 px");
    hint
}

// Resize from the same upper-left anchor as dragging the corner. Keyboard
// increments are in canvas pixels and independent of snap and display zoom.
fn resize_steps(layers: &[BoardLayer], ids: &[String], key: &str, large: bool)
    -> Result<(f64, f64), &'static str>
{
    let bounds = selection_bounds(layers, ids).ok_or("Select an unlocked layer to resize.")?;
    let step = if large { 10. } else { 1. };
    let (dx, dy) = match key {
        "left" => (-step, 0.),
        "right" => (step, 0.),
        "up" => (0., -step),
        "down" => (0., step),
        _ => return Err("Use an arrow key to resize."),
    };
    let scale = |extent: f64, delta: f64| {
        (extent + delta).max(extent.min(8.)) / extent
    };
    let (sx, sy) = (scale(bounds.w, dx), scale(bounds.h, dy));
    if !sx.is_finite() || !sy.is_finite() || (sx == 1. && sy == 1.) {
        return Err("The selection is already at its minimum size.");
    }
    let selected: BTreeSet<_> = ids.iter().collect();
    for layer in layers.iter().filter(|l| !l.locked && selected.contains(&l.id)) {
        if layer.hidden {
            return Err("Show or deselect hidden layers before resizing.");
        }
        let x = bounds.x + (layer.x - bounds.x) * sx;
        let y = bounds.y + (layer.y - bounds.y) * sy;
        if !(f64::EPSILON..=32768.).contains(&(layer.width * sx))
            || !(f64::EPSILON..=32768.).contains(&(layer.height * sy))
            || x.abs() > 100000. || y.abs() > 100000.
        {
            return Err("This resize would exceed the layer size or position limits.");
        }
    }
    Ok((sx, sy))
}

fn coords(p: Point<Pixels>, b: Bounds<Pixels>, zoom: f64) -> Position {
    Position {
        x: f64::from(f32::from(p.x - b.origin.x)) / zoom,
        y: f64::from(f32::from(p.y - b.origin.y)) / zoom,
    }
}

/// Same front-to-back order as the layer list. Keep the active layer last
/// so moving backward with Shift can extend the selection repeatedly.
fn browse_layers(boards: &Boards, current: &[String], key: &str, extend: bool) -> Vec<String> {
    let stack: Vec<_> = boards
        .hit_layers
        .iter()
        .rev()
        .filter(|layer| !layer.hidden && !layer.locked)
        .collect();
    if stack.is_empty() {
        return Vec::new();
    }
    let last = stack.len() - 1;
    let position = current
        .last()
        .and_then(|id| stack.iter().position(|n| &n.id == id));
    let index = match key {
        "home" => 0,
        "end" => last,
        "pageup" => position.map_or(last, |i| i.saturating_sub(1)),
        _ => position.map_or(0, |i| (i + 1).min(last)),
    };
    let next = stack[index];
    let mut ids = if extend { current.to_vec() } else { Vec::new() };
    ids.retain(|id| id != &next.id);
    ids.push(next.id.clone());
    ids
}
fn apply(
    view: &mut OrdinaryStartupView,
    action: Action,
    label: &'static str,
    cx: &mut Context<OrdinaryStartupView>,
) {
    view.work.apply_direct(
        view.saved.inputs.work_package(),
        editing::DirectEdit::Manage(action),
        label,
        cx,
    );
}
// Reject malformed or implausibly large layout geometry before painting individual tiles.
fn checkerboard_ranges(left: f32, right: f32, top: f32, bottom: f32) -> Option<(std::ops::Range<i32>, std::ops::Range<i32>)> {
    fn axis(start: f32, end: f32) -> Option<std::ops::Range<i32>> {
        let lo = (start / 8.).floor();
        let hi = (end / 8.).ceil();
        if !lo.is_finite() || !hi.is_finite() || lo < i32::MIN as f32
            || hi >= i32::MAX as f32 || hi <= lo { return None; }
        Some(lo as i32..hi as i32)
    }
    let columns = axis(left, right)?;
    let rows = axis(top, bottom)?;
    let count = (i64::from(columns.end) - i64::from(columns.start))
        .checked_mul(i64::from(rows.end) - i64::from(rows.start))?;
    (count <= 4_194_304).then_some((columns, rows))
}

#[cfg(test)]
mod checkerboard_range_tests {
    use super::checkerboard_ranges;
    #[test]
    fn checkerboard_rejects_unbounded_and_nonfinite_layout() {
        assert_eq!(checkerboard_ranges(0., 16., 0., 8.), Some((0..2, 0..1)));
        assert_eq!(checkerboard_ranges(-8., 8., 0., 8.), Some((-1..1, 0..1)));
        assert!(checkerboard_ranges(0., f32::INFINITY, 0., 8.).is_none());
        assert!(checkerboard_ranges(0., 1_000_000., 0., 1_000_000.).is_none());
        assert!(checkerboard_ranges(0., 0., 0., 8.).is_none());
    }
}

pub(super) fn checkerboard() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |board, _, window, _| {
            let visible = board.intersect(&window.content_mask().bounds);
            if visible.size.width <= px(0.) || visible.size.height <= px(0.) {
                return;
            }
            window.paint_quad(fill(visible, rgb(0xffffff)));
            // The original 16 px repeating conic tile contains four 8 px squares.
            let tile = 8.;
            let Some((columns, rows)) = checkerboard_ranges(
                f32::from(visible.left() - board.left()), f32::from(visible.right() - board.left()),
                f32::from(visible.top() - board.top()), f32::from(visible.bottom() - board.top()),
            ) else { return; };
            for y in rows {
                for x in columns.clone().filter(|x| (x ^ y) & 1 != 0) {
                    let bounds = Bounds::new(
                        point(
                            board.left() + px(x as f32 * tile),
                            board.top() + px(y as f32 * tile),
                        ),
                        size(px(tile), px(tile)),
                    );
                    window.paint_quad(fill(bounds.intersect(&visible), rgb(0xdddddd)));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
pub(super) fn interactive(
    board: Stateful<Div>,
    work: &WorkBrowse,
    frame: &Preview,
    boards: &Boards,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let saved_ids = work
        .objects
        .as_ref()
        .map(|p| p.selected_layer_ids(&frame.item, frame.revision, &boards.active))
        .unwrap_or_default();
    let bounds = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let measured = bounds.clone();
    let zoom = frame.zoom;
    let marquee = frame.gesture.as_ref().filter(|g| g.mode == Mode::Marquee);
    let ids = marquee
        .map(|g| g.marquee_ids(boards, zoom))
        .unwrap_or(saved_ids);
    let rect = marquee.map(|g| BoxGeometry::between(g.start, g.current));
    let drag = frame.gesture.as_ref().filter(|g| g.mode != Mode::Marquee);
    let t = drag.map(|g| g.change(&boards.active));
    let selected: std::collections::BTreeSet<_> = ids.iter().collect();
    let outlines: Vec<_> = boards
        .hit_layers
        .iter()
        .filter(|n| !n.hidden && selected.contains(&n.id))
        .map(|n| {
            let b = BoxGeometry::from(n);
            let geometry = if let Some((g, t)) = drag.zip(t.as_ref()).filter(|_| !n.locked) {
                g.preview(b, t)
            } else {
                b
            };
            (geometry, !n.locked && marquee.is_none())
        })
        .collect();
    let overlay = canvas(
        move |b, _, _| measured.set(Some(b)),
        move |b, _, window, _| {
            let project = |p: Position| {
                point(
                    b.origin.x + px((p.x * zoom) as f32),
                    b.origin.y + px((p.y * zoom) as f32),
                )
            };
            if let Some(rect) = rect.filter(|r| r.w.max(r.h) * zoom >= 2.) {
                let origin = project(rect.world(0., 0.));
                let end = project(rect.world(rect.w, rect.h));
                window.paint_quad(fill(
                    Bounds::new(
                        origin,
                        size(
                            (end.x - origin.x).max(px(1.)),
                            (end.y - origin.y).max(px(1.)),
                        ),
                    ),
                    rgba(0x8069ff30),
                ));
                let mut border = PathBuilder::stroke(px(1.));
                border.move_to(origin);
                border.line_to(point(end.x, origin.y));
                border.line_to(end);
                border.line_to(point(origin.x, end.y));
                border.line_to(origin);
                if let Ok(path) = border.build() {
                    window.paint_path(path, rgb(0x8069ff));
                }
            }
            for (g, handles) in &outlines {
                let mut line = PathBuilder::stroke(px(2.));
                line.move_to(project(g.world(0., 0.)));
                for (x, y) in [(g.w, 0.), (g.w, g.h), (0., g.h), (0., 0.)] {
                    line.line_to(project(g.world(x, y)));
                }
                if let Ok(path) = line.build() {
                    window.paint_path(path, rgb(0x8069ff));
                }
                if *handles {
                    for (mode, x, y, size) in g.handles(zoom) {
                        let center = project(g.world(x, y));
                        let length = px((size * zoom) as f32);
                        if mode == Mode::Rotate {
                            let mut arm = PathBuilder::stroke(px(1.));
                            arm.move_to(project(g.world(g.w / 2., 0.)));
                            arm.line_to(center);
                            if let Ok(path) = arm.build() {
                                window.paint_path(path, rgb(0x8069ff));
                            }
                        }
                        window.paint_quad(fill(
                            Bounds::new(
                                point(center.x - length / 2., center.y - length / 2.),
                                gpui_kit::size(length, length),
                            ),
                            rgb(0x8069ff),
                        ));
                        if mode == Mode::Rotate {
                            let inner = length - px(4.);
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(center.x - inner / 2., center.y - inner / 2.),
                                    gpui_kit::size(inner, inner),
                                ),
                                rgb(0xffffff),
                            ));
                        }
                    }
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full();
    let zoom_down = bounds.clone();
    let zoom_move = bounds.clone();
    let focus = frame.focus.clone();
    // The input surface covers both the bitmap and guides so their hitboxes cannot intercept a drag.
    let input = div()
        .id("work.canvas.input")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .role(Role::Group)
        .aria_label(format!(
            "Canvas layer editor. {} selected. Drag empty space to select. Shift extends selection. Page Up and Page Down browse layers. Arrow keys move. Enter edits text.",
            ids.len()
        ))
        .track_focus(&crate::accessibility::tab_target(&focus, true))
        .child(overlay)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |v, e: &MouseDownEvent, window, cx| {
                if v.work.busy || v.work.fenced || v.work.has_unsaved() {
                    return;
                }
                let Some(b) = zoom_down.get() else {
                    return;
                };
                let at = coords(e.position, b, zoom);
                trace(format_args!(
                    "canvas pointer down at {:.1},{:.1} within {:.1} x {:.1}",
                    at.x,
                    at.y,
                    f32::from(b.size.width),
                    f32::from(b.size.height)
                ));
                let Some((item, revision, doc)) = &v.work.selected else {
                    return;
                };
                let Some(boards) = doc.controls.canvas() else {
                    return;
                };
                let Some(frame) = &mut v.work.visual else {
                    return;
                };
                if frame.item != *item || frame.revision != *revision || !frame.target.matches(doc)
                {
                    return;
                }
                let panel = v
                    .work
                    .objects
                    .get_or_insert_with(|| objects::Panel::open(false, window, cx));
                let selected = panel.selected_layer_ids(item, *revision, &boards.active);
                let selection: BTreeSet<_> = selected.iter().collect();
                // Handles are painted above the scene, including when their owning
                // layer is underneath another layer in the stack.
                let hit = boards.hit_layers.iter().rev()
                    .filter(|n| !n.hidden && !n.locked && selection.contains(&n.id))
                    .find_map(|n| BoxGeometry::from(n).handle_hit(at, zoom).map(|mode| (n, mode)))
                    .or_else(|| boards.hit_layers.iter().rev()
                        .find(|n| !n.hidden && BoxGeometry::from(*n).contains(at))
                        .map(|n| (n, Mode::Move)));
                frame.gesture = None;
                if hit.is_some_and(|(n, _)| n.locked) {
                    return;
                }
                focus.focus(window, cx);
                if let Some((node, _)) = hit {
                    panel.pick_canvas_layer(item, *revision, doc, Some(&node.id), e.modifiers.shift);
                }
                if let Some((node, Mode::Move)) =
                    hit.filter(|(node, _)| e.click_count == 2 && node.text_page.is_some())
                {
                    let id = node.id.clone();
                    v.work.edit_canvas_text(&id, window, cx);
                    cx.stop_propagation();
                    return;
                }
                let gesture = if let Some((_, mode)) = hit {
                    let ids = panel.selected_layer_ids(item, *revision, &boards.active);
                    selection_bounds(&boards.hit_layers, &ids).map(|bounds| (mode, bounds, ids))
                } else {
                    let ids = if e.modifiers.shift { selected } else { Vec::new() };
                    Some((Mode::Marquee, BoxGeometry::between(at, at), ids))
                };
                frame.gesture = gesture.map(|(mode, bounds, ids)| Gesture {
                    active: Arc::new(AtomicBool::new(true)),
                    rendering: false,
                    last_request: None,
                    image: None,
                    start: at,
                    current: at,
                    bounds,
                    ids,
                    mode,
                    proportional: e.modifiers.shift,
                    snap: frame.snap && !e.modifiers.alt,
                });
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
            if !e.dragging() {
                return;
            }
            if let Some((frame, b)) = v
                .work
                .visual
                .as_mut()
                .zip(zoom_move.get())
            {
                let Some(g) = frame.gesture.as_mut() else { return; };
                g.current = coords(e.position, b, zoom);
                g.proportional = e.modifiers.shift;
                g.snap = frame.snap && !e.modifiers.alt;
                render_drag(v, cx);
                cx.notify();
            }
        }));
    let release = move |v: &mut OrdinaryStartupView,
                        e: &MouseUpEvent,
                        _: &mut Window,
                        cx: &mut Context<OrdinaryStartupView>| {
        let Some(frame) = &mut v.work.visual else {
            return;
        };
        let Some(mut g) = frame.gesture.take() else {
            return;
        };
        let Some(b) = bounds.get() else {
            return;
        };
        g.current = coords(e.position, b, zoom);
        g.proportional = e.modifiers.shift;
        g.snap = frame.snap && !e.modifiers.alt;
        let Target::Surface { id, .. } = &frame.target else {
            return;
        };
        let Some((item, revision, doc)) = &v.work.selected else {
            return;
        };
        if frame.item != *item || frame.revision != *revision || !frame.target.matches(doc) {
            return;
        }
        if g.mode == Mode::Marquee {
            if let (Some(boards), Some(panel)) = (doc.controls.canvas(), &mut v.work.objects) {
                panel.restore_canvas_selection(item, *revision, doc, &g.marquee_ids(boards, zoom));
            }
            cx.notify();
            return;
        }
        if g.start.x != g.current.x || g.start.y != g.current.y {
            let change = g.change(id);
            trace(format_args!(
                "canvas pointer up selected {}, displacement {:.1},{:.1}",
                change.ids.len(),
                change.dx,
                change.dy
            ));
            if change.dx != 0.
                || change.dy != 0.
                || change.scale_x != 1.
                || change.scale_y != 1.
                || change.rotation != 0.
            {
                apply(v, Action::Transform(change), "Canvas transform saved", cx);
            }
        }
        cx.notify();
    };
    let input = input
        .on_mouse_up(MouseButton::Left, cx.listener(release.clone()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(release))
        .on_key_down(cx.listener(|v, e: &KeyDownEvent, window, cx| {
            if v.work.busy || v.work.fenced || v.work.has_unsaved() {
                return;
            }
            let Some((item, revision, doc)) = &v.work.selected else {
                return;
            };
            let Some(boards) = doc.controls.canvas() else {
                return;
            };
            let k = &e.keystroke;
            if k.modifiers.alt
                || v.work.visual.as_ref().is_none_or(|f| {
                    f.item != *item || f.revision != *revision || !f.target.matches(doc)
                })
            {
                return;
            }
            let command = k.modifiers.control || k.modifiers.platform;
            if v.work.visual.as_ref().is_some_and(|f| f.gesture.is_some()) {
                if k.key == "escape" {
                    if let Some(frame) = &mut v.work.visual {
                        frame.gesture = None;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
                return;
            }
            let key = k.key.as_str();
            if k.modifiers.control && !k.modifiers.platform && doc.controls.boards.is_some()
                && matches!(key, "left" | "right" | "up" | "down")
            {
                if e.prefer_character_input || !window.is_window_active()
                    || crate::ordinary_startup_view::native_composition()
                    || !v.work.visual.as_ref().is_some_and(|f| f.focus.is_focused(window) && !f.rendering && matches!(f.target, Target::Surface { original_images: false, .. }))
                {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
                if e.is_held { return; }
                let Some(panel) = &v.work.objects else { return };
                let ids = panel.selected_layer_ids(item, *revision, &boards.active);
                match resize_steps(&boards.hit_layers, &ids, key, k.modifiers.shift) {
                    Ok((scale_x, scale_y)) => {
                        let change = TransformSelection {
                            surface: boards.active.clone(), ids, dx: 0., dy: 0.,
                            scale_x, scale_y, rotation: 0.,
                        };
                        if change.permits(boards) {
                            apply(v, Action::Transform(change), "Canvas selection resized", cx);
                        }
                    }
                    Err(reason) => {
                        v.work.notice = Some(reason.into());
                        cx.notify();
                    }
                }
                return;
            }
            if command && !k.modifiers.shift && doc.controls.boards.is_some() {
                let transfer = match key {
                    "c" => Some(LayerTransfer::Copy),
                    "x" => Some(LayerTransfer::Cut),
                    "v" => Some(LayerTransfer::Paste),
                    "d" => Some(LayerTransfer::Duplicate),
                    _ => None,
                };
                if let Some(transfer) = transfer {
                    cx.stop_propagation();
                    if !e.is_held {
                        v.work.objects.get_or_insert_with(|| objects::Panel::open(false, window, cx));
                        v.work.transfer_canvas_layers(transfer, cx);
                    }
                    return;
                }
            }
            if (command && !matches!(key, "a" | "g"))
                || (!command
                    && !matches!(
                        key,
                        "home"
                            | "end"
                            | "pageup"
                            | "pagedown"
                            | "escape"
                            | "enter"
                            | "backspace"
                            | "delete"
                            | "left"
                            | "right"
                            | "up"
                            | "down"
                    ))
            {
                return;
            }
            let panel = v
                .work
                .objects
                .get_or_insert_with(|| objects::Panel::open(false, window, cx));
            let ids = panel.selected_layer_ids(item, *revision, &boards.active);
            if command {
                if key == "a" {
                    let all: Vec<_> = boards
                        .hit_layers
                        .iter()
                        .rev()
                        .filter(|n| !n.hidden && !n.locked)
                        .map(|n| n.id.clone())
                        .collect();
                    panel.restore_canvas_selection(item, *revision, doc, &all);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if doc.controls.boards.is_none() {
                    return;
                }
                let (operation, label) = match (key, k.modifiers.shift) {
                    ("g", false) => (SelectionAction::Group, "Selected layers grouped"),
                    ("g", true) => (SelectionAction::Ungroup, "Selected layers ungrouped"),
                    _ => return,
                };
                cx.stop_propagation();
                if e.is_held {
                    return;
                }
                let change = SelectedLayers {
                    surface: boards.active.clone(),
                    ids,
                    operation,
                };
                if change.permits(boards) {
                    apply(v, Action::Selected(change), label, cx);
                }
                return;
            }
            if matches!(key, "home" | "end" | "pageup" | "pagedown") {
                let next = browse_layers(boards, &ids, key, k.modifiers.shift);
                panel.restore_canvas_selection(item, *revision, doc, &next);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "escape" {
                panel.pick_canvas_layer(item, *revision, doc, None, false);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if ids.is_empty() {
                return;
            }
            if key == "enter"
                && ids.len() == 1
                && boards
                    .hit_layers
                    .iter()
                    .any(|n| n.id == ids[0] && n.text_page.is_some() && !n.hidden && !n.locked)
            {
                v.work.edit_canvas_text(&ids[0], window, cx);
                cx.stop_propagation();
                return;
            }
            let surface = boards.active.clone();
            if matches!(k.key.as_str(), "delete" | "backspace") {
                apply(
                    v,
                    Action::Selected(SelectedLayers {
                        surface,
                        ids,
                        operation: SelectionAction::Delete,
                    }),
                    "Selected layers deleted",
                    cx,
                );
            } else {
                let step = if k.modifiers.shift { 10. } else { 1. };
                let (dx, dy) = match k.key.as_str() {
                    "left" => (-step, 0.),
                    "right" => (step, 0.),
                    "up" => (0., -step),
                    "down" => (0., step),
                    _ => return,
                };
                apply(
                    v,
                    Action::Transform(TransformSelection {
                        surface,
                        ids,
                        dx,
                        dy,
                        rotation: 0.,
                        scale_x: 1.,
                        scale_y: 1.,
                    }),
                    "Canvas transform saved",
                    cx,
                );
            }
            cx.stop_propagation();
        }));
    board.child(input)
}

#[cfg(test)]
mod canvas_keyboard_resize_tests {
    use super::{resize_steps, BoardLayer};

    fn layer(id: &str, x: f64, width: f64) -> BoardLayer {
        BoardLayer {
            shape: None, is_text: false, style: Default::default(), text_page: None,
            id: id.into(), group_id: None, locked: false, hidden: false,
            x, y: 0., width, height: 20., rotation: 0., opacity: 1.,
        }
    }

    #[test]
    fn keyboard_resizes_the_unlocked_union_on_one_axis() {
        let mut locked = layer("locked", -90., 12.);
        locked.locked = true;
        let layers = [layer("a", 0., 12.), layer("b", 30., 10.), locked];
        let ids = ["a".into(), "b".into(), "locked".into()];
        assert_eq!(resize_steps(&layers, &ids, "right", false), Ok((41. / 40., 1.)));
        assert_eq!(resize_steps(&layers, &ids, "left", true), Ok((0.75, 1.)));
        assert_eq!(resize_steps(&layers, &ids, "up", false), Ok((1., 0.95)));
        assert_eq!(resize_steps(&layers, &ids, "down", true), Ok((1., 1.5)));
    }

    #[test]
    fn keyboard_respects_small_hidden_locked_and_oversized_layers() {
        let ids = ["a".into()];
        let mut layers = [layer("a", 0., 10.)];
        assert_eq!(resize_steps(&layers, &ids, "left", true), Ok((0.8, 1.)));
        layers[0].width = 4.;
        assert!(resize_steps(&layers, &ids, "left", false).is_err());
        assert_eq!(resize_steps(&layers, &ids, "right", false), Ok((1.25, 1.)));
        layers[0].hidden = true;
        assert!(resize_steps(&layers, &ids, "right", false).is_err());
        layers[0].hidden = false;
        layers[0].locked = true;
        assert!(resize_steps(&layers, &ids, "right", false).is_err());
        layers[0].locked = false;
        layers[0].width = 32768.;
        assert!(resize_steps(&layers, &ids, "right", false).is_err());
    }
}
