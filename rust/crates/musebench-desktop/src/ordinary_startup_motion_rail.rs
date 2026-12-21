//! Motion tracks use scene-local milliseconds. Only preview requests use
//! absolute document time. Every edit goes through the reviewed inspector.
use super::*;
use crate::accessibility::DirectControlActivation as _;

const NAME: f32 = 104.;
const RULER: f32 = 30.;
const LANE: f32 = 36.;
const PAD: f32 = 14.;
const MARK: f32 = 24.;

#[derive(Clone)]
struct Drag {
    index: Arc<MotionIndex>,
    key: String,
}

struct Marker;
impl gpui_kit::Render for Marker {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div().bg(rgb(0x376ba3)).child("◆")
    }
}

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Select,
    Pick(u32),
    Transform { tick: u32, pose: Pose, easing: &'static str },
    Move(u32),
    Remove,
}

pub(super) fn current(v: &OrdinaryStartupView, index: &Arc<MotionIndex>) -> bool {
    !v.work.busy && !v.work.fenced && !v.work.has_unsaved()
        && v.work.objects.as_ref().is_some_and(|p| p.animation.is_some())
        && v.work.selected.as_ref().and_then(|(_, _, d)| d.controls.animation.as_ref())
            .is_some_and(|p| Arc::ptr_eq(index, &p.index))
}

fn seek(
    v: &mut OrdinaryStartupView,
    index: &Arc<MotionIndex>,
    scene: &str,
    tick: u32,
    win: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    if !current(v, index) { return; }
    let Some(s) = index.scene(scene) else { return; };
    let tick = tick.min(s.duration);
    let Some(f) = form(v) else { return; };
    f.scene = Some(scene.to_owned());
    f.seconds.update(cx, |i, cx| i.set_value((f64::from(tick) / 1000.).to_string(), win, cx));
    refresh_node_value(v, win, cx);
    v.work.seek_motion_frame(v.saved.inputs.work_package(), s.start.saturating_add(tick), win, cx);
    cx.notify();
}

fn accept(
    v: &mut OrdinaryStartupView,
    entry: &Entry,
    op: Operation,
    win: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let Some((_, _, doc)) = &v.work.selected else { return; };
    let Some(page) = &doc.controls.animation else { return; };
    let index = page.index.clone();
    let edit = match (op, entry) {
        (Operation::Select, _) | (Operation::Pick(_), Entry::Node(_)) => None,
        (Operation::Transform { tick, pose, easing }, Entry::Node(n)) => Some(Change::Transform {
            scene: n.scene.clone(), node: n.id.clone(), tick, pose, easing: easing.into(),
        }),
        (Operation::Move(tick), Entry::Key(k)) if k.tick == tick => None,
        (Operation::Move(tick), Entry::Key(k)) => Some(Change::Move {
            scene: k.scene.clone(), track: k.track.clone(), key: k.id.clone(), tick,
        }),
        (Operation::Remove, Entry::Key(k)) => Some(Change::Delete {
            scene: k.scene.clone(), track: k.track.clone(), key: k.id.clone(),
        }),
        _ => return,
    };
    if edit.as_ref().is_some_and(|edit| !edit.permitted(page)) {
        v.work.notice = Some(if matches!(op, Operation::Transform { .. }) {
            "Choose a different position, scale or rotation within the animation limits."
        } else {
            "This track already has a keyframe at that time. Choose a free time."
        }.into());
        cx.notify();
        return;
    }
    let Some(f) = form(v) else { return; };
    f.select(entry, win, cx);
    if let Operation::Transform { tick, .. } | Operation::Pick(tick) = op {
        f.seconds.update(cx, |i, cx| i.set_value((f64::from(tick) / 1000.).to_string(), win, cx));
        if let Entry::Node(n) = entry { f.sample(n, win, cx); }
        if matches!(op, Operation::Pick(_)) {
            cx.notify();
            return;
        }
    }
    if let Some(edit) = edit {
        v.work.apply_direct(
            v.saved.inputs.work_package(),
            DirectEdit::Manage(Action::Animation(edit)),
            "Animation saved",
            cx,
        );
    } else {
        let (scene, tick) = match entry {
            Entry::Scene(s) => (s.id.as_str(), 0),
            Entry::Key(k) => (k.scene.as_str(), k.tick),
            Entry::Node(n) => (n.scene.as_str(), f.time(cx, n.duration).unwrap_or(0)),
        };
        seek(v, &index, scene, tick, win, cx);
    }
    cx.notify();
}

pub(super) fn jump(
    v: &mut OrdinaryStartupView,
    index: &Arc<MotionIndex>,
    target: &str,
    op: Operation,
    win: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    if !current(v, index) { return; }
    let Some((item, rev, doc)) = &v.work.selected else { return; };
    let Some(page) = &doc.controls.animation else { return; };
    if let Some(entry) = page.rows.iter().find(|r| id(r) == target).cloned() {
        accept(v, &entry, op, win, cx);
        return;
    }
    let Some(number) = index.page(target) else { return; };
    let (item, rev, text, key) = (item.clone(), *rev, doc.text_page, target.to_owned());
    let generation = v.work.generation;
    let index = index.clone();
    let owner = v.work.owner.clone();
    v.work.busy = true;
    let task = cx.background_executor().spawn(async move {
        let mut guard = owner.try_lock().ok()?;
        let read = guard.as_mut()?.document(&item, rev, text, number).ok()?;
        let row = read.controls.animation.as_ref()?.rows.iter().find(|e| id(e) == key)?.clone();
        Some((item, rev, read, row))
    });
    cx.spawn_in(win, async move |weak, cx| {
        let result = task.await;
        let _ = weak.update_in(cx, |v, win, cx| {
            if v.work.generation != generation { return; }
            v.work.busy = false;
            if current(v, &index) {
                if let Some((item, rev, read, row)) = result {
                    if v.work.selected.as_ref().is_some_and(|(old, r, _)| *old == item && *r == rev) {
                        v.work.selected = Some((item, rev, read));
                        accept(v, &row, op, win, cx);
                    }
                } else {
                    v.work.notice = Some("Work is busy or the animation changed. Try again or reopen it before editing this track.".into());
                }
            }
            cx.notify();
        });
    }).detach();
    cx.notify();
}

fn handle_key(
    v: &mut OrdinaryStartupView,
    key: &Drag,
    event: &gpui_kit::KeyDownEvent,
    win: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let k = &event.keystroke;
    if k.modifiers.control || k.modifiers.alt || k.modifiers.platform { return; }
    let Some(row) = key.index.key(&key.key) else { return; };
    let step = if k.modifiers.shift { 100 } else { 10 };
    let op = match k.key.as_str() {
        "left" => Operation::Move(row.tick.saturating_sub(step)),
        "right" => Operation::Move(row.tick.saturating_add(step).min(row.duration)),
        "delete" | "backspace" => Operation::Remove,
        "enter" | "space" => Operation::Select,
        _ => return,
    };
    cx.stop_propagation();
    jump(v, &key.index, &key.key, op, win, cx);
}

fn marker(
    index: &Arc<MotionIndex>,
    key: &MotionKey,
    x: f32,
    top: f32,
    selected: bool,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let drag = Drag { index: index.clone(), key: key.id.clone() };
    let click = drag.clone();
    let keyboard = drag.clone();
    let name = format!(
        "{} keyframe at {:.3} seconds, {}, {}{}",
        key.property, f64::from(key.tick) / 1000., key.value, key.easing,
        if selected { ", selected" } else { "" }
    );
    let marker_id = format!("work.motion.mark.{}", key.id);
    let tile = div().id(SharedString::from(marker_id.clone())).accessibility_id(marker_id)
        .absolute().left(px(x - MARK / 2.)).top(px(top + (LANE - MARK) / 2.))
        .w(px(MARK)).h(px(MARK)).rounded_md().flex().items_center().justify_center()
        .bg(rgb(if selected { 0x9b4a0f } else { 0x365882 })).text_color(rgb(0xffffff))
        .role(Role::Button).aria_label(name).child("◆")
        .on_control_click(busy, cx.listener(move |v, _, win, cx| {
            jump(v, &click.index, &click.key, Operation::Select, win, cx)
        }));
    if busy { return tile; }
    tile.focusable().tab_stop(true).cursor_pointer()
        .on_key_down(cx.listener(move |v, e, win, cx| handle_key(v, &keyboard, e, win, cx)))
        .on_drag(drag, |_, _, _, cx| cx.new(|_| Marker))
}

fn browse(
    index: &Arc<MotionIndex>,
    key: &'static str,
    label: String,
    target: Option<&str>,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Button {
    let target = target.map(str::to_owned);
    let index = index.clone();
    Button::new(key).label(label).on_activate(
        busy || target.is_none(),
        cx.listener(move |v, _, win, cx| {
            if let Some(id) = &target { jump(v, &index, id, Operation::Select, win, cx); }
        }),
    )
}

fn zoom(
    key: &'static str,
    label: &'static str,
    factor: f32,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Button {
    Button::new(key).label(label).on_activate(busy, cx.listener(move |v, _, _, cx| {
        let Some(f) = form(v) else { return; };
        f.zoom = if factor == 0. { 1. } else { (f.zoom * factor).clamp(1., 128.) };
        if f.zoom == 1. { f.rail.set_offset(point(px(0.), px(0.))); }
        cx.notify();
    }))
}

fn local_tick(
    f: &Form,
    pos: gpui_kit::Point<gpui_kit::Pixels>,
    width: f32,
    duration: u32,
) -> Option<u32> {
    let p = pos - f.rail.bounds().origin;
    if f32::from(p.x) < NAME || width <= 0. { return None; }
    let x = (f32::from(p.x - f.rail.offset().x) - NAME - PAD).clamp(0., width);
    Some((f64::from(x) * f64::from(duration) / f64::from(width)).round() as u32)
}

pub(super) fn render(
    f: &Form,
    page: &Page,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut panel = div().flex().flex_col().gap_2();
    let index = &page.index;
    let Some(scene) = f.scene.as_deref().and_then(|s| index.scene(s))
        .or_else(|| index.scenes.first()) else { return panel; };
    let scene_id = &scene.id;
    let duration = scene.duration;
    let scene_position = index.scenes.iter().position(|s| s.id == *scene_id).unwrap_or_default();
    let layers = index.layers.iter().filter(|n| n.scene == *scene_id).collect::<Vec<_>>();
    let key = f.selection().and_then(|id| index.key(id));
    let node = key.map(|k| k.node.as_str()).or_else(|| f.selection());
    let position = layers.iter().position(|n| Some(n.id.as_str()) == node).unwrap_or_default();
    let layer = layers.get(position).copied();
    let tick = f.time(cx, duration);
    let mut navigation = div().flex().flex_wrap().gap_2()
        .child(browse(index, "work.motion.scene.prev", "Previous scene".into(),
            scene_position.checked_sub(1).and_then(|i| index.scenes.get(i)).map(|s| s.id.as_str()), busy, cx))
        .child(browse(index, "work.motion.scene.current", format!("Edit scene {} · {}", scene_position + 1, scene.name),
            Some(scene_id), busy, cx))
        .child(browse(index, "work.motion.scene.next", "Next scene".into(),
            index.scenes.get(scene_position + 1).map(|s| s.id.as_str()), busy, cx));
    if let Some(n) = layer {
        navigation = navigation
            .child(browse(index, "work.motion.layer.prev", "Previous layer".into(),
                position.checked_sub(1).and_then(|i| layers.get(i)).map(|n| n.id.as_str()), busy, cx))
            .child(browse(index, "work.motion.layer.current", format!("Edit layer {} · {}", position + 1, n.name),
                Some(&n.id), busy, cx))
            .child(browse(index, "work.motion.layer.next", "Next layer".into(),
                layers.get(position + 1).map(|n| n.id.as_str()), busy, cx));
    }
    panel = panel.child(navigation).child(
        Button::new("work.motion.canvas.snap")
            .label(if f.snap { "Disable motion snapping" } else { "Enable motion snapping" })
            .on_activate(busy, cx.listener(|v, _, _, cx| {
                if let Some(f) = form(v) { f.snap = !f.snap; cx.notify(); }
            }))
    ).child("In a paused preview, drag a layer to move it. Use the corner to resize, hold Shift for proportions or drag the top handle to rotate.");
    let keys = index.keys.iter().filter(|k| k.scene == *scene_id &&
        layer.is_some_and(|n| k.node == n.id)).collect::<Vec<_>>();
    // Property order breaks ties for simultaneous keys, including dense tracks
    // where the markers overlap or the timeline is narrower than the keys.
    let mut ordered = keys.clone();
    ordered.sort_by_key(|k| (k.tick, PROPERTIES.iter().position(|p| *p == k.property)));
    let selected_key = ordered.iter().position(|k| Some(k.id.as_str()) == f.selection());
    let previous = if let Some(i) = selected_key {
        i.checked_sub(1).and_then(|n| ordered.get(n)).copied()
    } else {
        ordered.iter().rev().copied().find(|k| k.tick < tick.unwrap_or_default())
    };
    let next = if let Some(i) = selected_key {
        ordered.get(i + 1).copied()
    } else {
        ordered.iter().copied().find(|k| k.tick >= tick.unwrap_or_default())
    };
    let mut tools = div().flex().flex_wrap().gap_2()
        .child(browse(index, "work.motion.key.prev", "Previous keyframe".into(),
            previous.map(|k| k.id.as_str()), busy, cx))
        .child(browse(index, "work.motion.key.next", "Next keyframe".into(),
            next.map(|k| k.id.as_str()), busy, cx));
    for (name, label, at) in [
        ("work.motion.begin", "Scene start", Some(0)),
        ("work.motion.seek", "Preview playhead", tick),
        ("work.motion.end", "Scene end", Some(duration)),
    ] {
        let index = index.clone();
        let scene = scene_id.to_owned();
        tools = tools.child(Button::new(name).label(label).on_activate(
            busy || at.is_none(), cx.listener(move |v, _, win, cx| {
                if let Some(tick) = at { seek(v, &index, &scene, tick, win, cx); }
            })
        ));
    }
    tools = tools
        .child(zoom("work.motion.keys.out", "Zoom out of keyframes", 0.5, busy || f.zoom <= 1., cx))
        .child(zoom("work.motion.keys.in", "Zoom in to keyframes", 2., busy || f.zoom >= 128., cx))
        .child(zoom("work.motion.keys.fit", "Fit keyframes", 0., busy, cx));
    let viewport = f32::from(f.rail.bounds().size.width);
    let viewport = if viewport > 0. { viewport } else { 640. };
    let width = (viewport - NAME - 2. * PAD - 2.).max(300.) * f.zoom;
    let height = RULER + LANE * PROPERTIES.len() as f32;
    let left = -f32::from(f.rail.offset().x);
    let x_for = |t: u32| NAME + PAD + t as f32 / duration as f32 * width;
    let mut sheet = div().relative().flex_none().w(px(NAME + width + 2. * PAD)).h(px(height));
    for (i, _) in PROPERTIES.iter().enumerate() {
        sheet = sheet.child(div().absolute().left(px(NAME)).right_0()
            .top(px(RULER + LANE * i as f32)).h(px(LANE - 1.))
            .bg(rgb(if i % 2 == 0 { 0x223145 } else { 0x1b2839 })));
    }
    let step = ((duration as f32 * 80. / width).ceil() as u32).max(1);
    let start = ((left / width * duration as f32) as u32 / step) * step;
    for t in (start..=duration).step_by(step as usize).take(80) {
        let x = x_for(t);
        if x > left + viewport + 60. { break; }
        sheet = sheet.child(div().absolute().left(px(x)).top_0().child(format!("{:.3}", f64::from(t) / 1000.)));
    }
    if let Some(t) = tick {
        sheet = sheet.child(div().absolute().left(px(x_for(t))).w(px(2.)).top(px(RULER))
            .bottom_0().bg(rgb(0xf5ab4a)));
    }
    let scene = scene_id.to_owned();
    let clicked = index.clone();
    sheet = sheet.child(div().absolute().left(px(NAME)).right_0().top_0().bottom_0()
        .on_mouse_down(gpui_kit::MouseButton::Left, cx.listener(move |v, e: &gpui_kit::MouseDownEvent, win, cx| {
            if busy || !current(v, &clicked) { return; }
            let Some(f) = form(v) else { return; };
            if let Some(tick) = local_tick(f, e.position, width, duration) {
                seek(v, &clicked, &scene, tick, win, cx);
            }
        })));
    let mut shown = 0;
    let mut skipped = 0;
    for k in keys.iter().copied().filter(|k| Some(k.id.as_str()) != f.selection()).chain(key) {
        let Some(i) = PROPERTIES.iter().position(|p| *p == k.property) else { continue; };
        let x = x_for(k.tick);
        let selected = Some(k.id.as_str()) == f.selection();
        if !selected {
            if x < left + NAME - 70. || x > left + viewport + 70. { continue; }
            if shown >= 160 { skipped += 1; continue; }
            shown += 1;
        }
        sheet = sheet.child(marker(index, k, x, RULER + LANE * i as f32, selected, busy, cx));
    }
    for (i, p) in PROPERTIES.iter().enumerate() {
        sheet = sheet.child(div().absolute().left(px(left)).top(px(RULER + i as f32 * LANE))
            .h(px(LANE - 1.)).w(px(NAME)).bg(rgb(0x26394f)).text_color(rgb(0xffffff))
            .block_mouse_except_scroll().p_2().child(*p));
    }
    let current_index = index.clone();
    panel = panel.child(tools)
        .child(div().id("work.motion.keys.status").role(Role::Label)
            .aria_value(format!("{} keyframes, {} milliseconds", keys.len(), duration))
            .child(format!("{} keyframes · {:.3} s · {}×", keys.len(), f64::from(duration) / 1000., f.zoom)))
        .child(div().id("work.motion.rail").role(Role::Group).aria_label("Keyframe timeline")
            .w_full().h(px(height + 18.)).flex_none().overflow_scroll().track_scroll(&f.rail)
            .on_drop(cx.listener(move |v, d: &Drag, win, cx| {
                if busy || !Arc::ptr_eq(&current_index, &d.index) || !current(v, &d.index) { return; }
                let Some(f) = form(v) else { return; };
                let Some(k) = d.index.key(&d.key) else { return; };
                if f.scene.as_ref().is_some_and(|s| *s != k.scene) { return; }
                if let Some(tick) = local_tick(f, win.mouse_position(), width, k.duration) {
                    jump(v, &d.index, &d.key, Operation::Move(tick), win, cx);
                }
            }))
            .on_scroll(cx.listener(|_, _, win, cx| {
                let weak = cx.entity().downgrade();
                win.on_next_frame(move |_, cx| { let _ = weak.update(cx, |_, cx| cx.notify()); });
            }))
            .child(sheet))
        .child("Click a track to preview. Drag a diamond or use Left and Right to move it by 10 ms. Hold Shift for 100 ms. Delete removes it.");
    if skipped > 0 {
        panel = panel.child(format!("{skipped} more markers in this range. Zoom in or use Next keyframe."));
    }
    panel
}

