use super::*;

const LABEL: f32 = 150.;
const RULER: f32 = 25.;
const TRACK: f32 = 70.;
const HEIGHT: f32 = 300.;

pub(super) fn reveal(f: &mut Form, start: u32, track: usize, tb: u64) {
    let visible = (f32::from(f.rail.bounds().size.width) - LABEL).max(0.);
    let x = (start as f32 / tb as f32 * f.zoom - visible / 3.).max(0.);
    let y = (RULER + track as f32 * TRACK - TRACK).max(0.);
    f.rail.set_offset(point(px(-x), px(-y)));
}

// Follow a selection, not ordinary scrolls. A later move can land the
// selected clip on another inspector page or another track.
pub(super) fn follow_selection(form: &mut Form, timeline: &Timeline, tb: u64) {
    let Some(entry) = form.clip.as_deref().and_then(|id| {
        timeline.index.entries().iter().find(|entry| entry.id == id)
    }) else {
        form.revealed = None;
        return;
    };
    let bounds = form.rail.bounds().size;
    let visible = f32::from(bounds.width) - LABEL;
    if visible <= 0. || form.revealed.as_ref().is_some_and(|(id, at, row, zoom)| {
        id == &entry.id && *at == entry.start && *row == entry.track && *zoom == form.zoom
    }) {
        return;
    }
    let pos = form.rail.offset();
    let x = entry.start as f32 / tb as f32 * form.zoom + f32::from(pos.x);
    let y = RULER + entry.track as f32 * TRACK + f32::from(pos.y);
    if x < 0. || x + 10. > visible || y < 0. || y + TRACK > f32::from(bounds.height) {
        reveal(form, entry.start, entry.track, tb);
    }
    form.revealed = Some((entry.id.clone(), entry.start, entry.track, form.zoom));
}

#[derive(Clone, Copy)]
enum Gesture {
    Move,
    Start,
    End,
}

#[derive(Clone)]
struct ClipDrag {
    owner: WeakEntity<OrdinaryStartupView>,
    index: Arc<musebench_core::work::creative_edit::controls::timeline::index::ClipIndex>,
    id: String,
    page: usize,
    gesture: Gesture,
}

impl ClipDrag {
    // Use the same native viewport, snapping and frame calculations while
    // dragging and on release. Nothing is published until a valid drop.
    fn proposal(
        &self, v: &OrdinaryStartupView, pointer: Point<Pixels>,
    ) -> Result<(Edit, String), &'static str> {
        if v.work.busy || v.work.fenced || v.work.has_unsaved() {
            return Err("Finish the current edit first.");
        }
        let form = v.work.objects.as_ref().and_then(|p| p.timeline.as_ref())
            .ok_or("Timeline closed.")?;
        let (_, _, doc) = v.work.selected.as_ref().ok_or("The project changed.")?;
        let t = doc.controls.timeline.as_ref().filter(|t| Arc::ptr_eq(&t.index, &self.index))
            .ok_or("The timeline changed.")?;
        let bounds = form.rail.bounds();
        let local = pointer - bounds.origin;
        if !f32::from(local.x).is_finite() || !f32::from(local.y).is_finite()
            || f32::from(local.x) < LABEL || local.x >= bounds.size.width
            || local.y < px(0.) || local.y >= bounds.size.height
        {
            return Err("Drop inside the timeline.");
        }
        let pos = local - form.rail.offset();
        let x = f32::from(pos.x) - LABEL;
        let y = f32::from(pos.y) - RULER;
        if !x.is_finite() || !y.is_finite() || x < 0. || y < 0. { return Err("Drop on a track."); }
        let track = t.tracks.get((y / TRACK).floor() as usize).ok_or("Drop on a track.")?;
        let clip = self.index.entries().iter().find(|c| c.id == self.id)
            .ok_or("The clip changed.")?;
        let tb = doc.controls.timebase;
        let unit = tb as f64 / f64::from(form.zoom);
        let tick = snapped(t, tb, f64::from(x) * unit, if form.snap { 8. * unit } else { 0. }, Some(&self.id))
            .ok_or("The timeline position is invalid.")?;
        if !t.group_editable(&self.id) { return Err("Unlock the linked tracks first."); }
        match self.gesture {
            Gesture::Move => {
                if track.locked { return Err("Unlock the destination track first."); }
                if !track.accepts(&clip.kind) { return Err("Choose a compatible track."); }
                let at = t.move_target(&self.id, tick, &track.id, tb)
                    .ok_or("Choose another time within the linked clips’ bounds.")?;
                let name: String = track.name.chars().take(30).collect();
                Ok((Edit::Move { at: tick, track: track.id.clone() },
                    format!("Move to {name} · {} s", seconds(at, tb))))
            }
            Gesture::Start | Gesture::End => {
                let old_end = clip.start + clip.duration;
                let edge = tick.clamp(clip.start, old_end);
                let (from, to, label) = match self.gesture {
                    Gesture::Start => (edge, old_end, "Trim start"),
                    _ => (clip.start, edge, "Trim end"),
                };
                let (start, end) = t.trim_target(&self.id, from, to, tb)
                    .ok_or("Keep at least one frame in every linked clip.")?;
                let at = if matches!(self.gesture, Gesture::Start) { start } else { end };
                let mode = if form.ripple { " · ripple" } else { "" };
                Ok((Edit::Trim { start: from, end: to, ripple: form.ripple },
                    format!("{label} · {} s · keep {} s{mode}", seconds(at, tb), seconds(end - start, tb))))
            }
        }
    }
}

struct DragLabel(ClipDrag);
impl gpui_kit::Render for DragLabel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let target = self.0.owner.upgrade().ok_or("Timeline closed.")
            .and_then(|view| self.0.proposal(view.read(cx), window.mouse_position()));
        let (color, label) = match target {
            Ok((_, label)) => (0x33568c, label),
            Err(reason) => (0x793a3a, reason.to_owned()),
        };
        div().bg(rgb(color)).text_color(rgb(0xffffff)).px_2().py_1().text_sm().child(label)
    }
}

fn drag_label(
    d: &ClipDrag,
    _: gpui_kit::Point<gpui_kit::Pixels>,
    _: &mut Window,
    cx: &mut gpui_kit::App,
) -> Entity<DragLabel> {
    cx.new(|_| DragLabel(d.clone()))
}

fn nudge(
    v: &mut OrdinaryStartupView,
    d: &ClipDrag,
    key: &gpui_kit::KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let k = &key.keystroke;
    if k.modifiers.control
        || k.modifiers.alt
        || k.modifiers.platform
        || v.work.busy
        || v.work.fenced
        || v.work.has_unsaved()
    {
        return;
    }
    let direction = match k.key.as_str() {
        "left" => -1,
        "right" => 1,
        _ => {
            if matches!(d.gesture, Gesture::Move)
                && v.work.objects.as_ref().and_then(|p| p.timeline.as_ref()).is_some_and(|f|
                    f.clip.as_ref() == Some(&d.id) && f.rail_focus.is_focused(window))
            {
                range::shortcut(v, &d.index, key, window, cx);
            }
            return;
        }
    };
    // The trim sliders are children of the movable tile. Consume the key
    // before validation so a rejected trim cannot bubble up as a clip move.
    window.prevent_default();
    cx.stop_propagation();
    adjust_edge(v, d, direction, None, window, cx);
}

fn adjust_edge(
    v: &mut OrdinaryStartupView, d: &ClipDrag, direction: i64, requested: Option<f64>,
    window: &mut Window, cx: &mut Context<OrdinaryStartupView>,
) {
    if v.work.busy || v.work.fenced || v.work.has_unsaved() { return; }
    let Some((_, _, doc)) = &v.work.selected else {
        return;
    };
    let Some(t) = doc
        .controls
        .timeline
        .as_ref()
        .filter(|t| Arc::ptr_eq(&t.index, &d.index))
    else {
        return;
    };
    let Some(c) = d.index.entries().iter().find(|e| e.id == d.id) else {
        return;
    };
    let Some(end) = c.start.checked_add(c.duration) else { return };
    let tb = doc.controls.timebase;
    if t.tracks[c.track].locked { return; }
    let next = if let Some(seconds) = requested {
        let raw = seconds * tb as f64;
        if !(0.0..=f64::from(i32::MAX)).contains(&raw) { return; }
        t.frame_at(raw.round() as u32, tb)
    } else {
        let current = if matches!(d.gesture, Gesture::End) { end } else { c.start };
        let Some(at) = t.adjacent_edit_frame(current, tb, direction > 0) else { return };
        at
    };
    let valid = match d.gesture {
        Gesture::Move => t.move_target(&d.id, next, &t.tracks[c.track].id, tb).is_some(),
        Gesture::Start => t.trim_target(&d.id, next, end, tb).is_some(),
        Gesture::End => t.trim_target(&d.id, c.start, next, tb).is_some(),
    };
    if !valid { return; }
    let ripple = v
        .work
        .objects
        .as_ref()
        .and_then(|p| p.timeline.as_ref())
        .is_some_and(|f| f.ripple);
    let edit = match d.gesture {
        Gesture::Move => Edit::Move {
            at: next,
            track: t.tracks[c.track].id.clone(),
        },
        Gesture::Start => Edit::Trim {
            start: next,
            end,
            ripple,
        },
        Gesture::End => Edit::Trim {
            start: c.start,
            end: next,
            ripple,
        },
    };
    jump_and_edit(v, &d.id, d.page, Some(edit), window, cx);
}

fn snapped(t: &Timeline, tb: u64, raw: f64, threshold: f64, exclude: Option<&str>) -> Option<u32> {
    if !threshold.is_finite() || threshold < 0. { return None; }
    let mut best = rounded_frame_tick(tb, t.frame_rate, raw)?;
    let mut distance = threshold + 1.;
    for clip in t.index.entries() {
        if exclude == Some(&clip.id) {
            continue;
        }
        for edge in [clip.start, clip.start.saturating_add(clip.duration)] {
            let d = (f64::from(edge) - raw).abs();
            if d <= threshold && d < distance {
                best = edge;
                distance = d;
            }
        }
    }
    Some(best)
}

fn rounded_frame_tick(tb: u64, rate: (u32, u32), raw: f64) -> Option<u32> {
    let (num, den) = rate;
    if tb == 0 || num == 0 || den == 0 || !raw.is_finite() || raw < 0.
        || raw > f64::from(u32::MAX) {
        return None;
    }
    let frame_time = tb as f64 * f64::from(den);
    let frame = (raw * f64::from(num) / frame_time).round();
    let rounded = (frame * frame_time / f64::from(num)).round();
    if !rounded.is_finite() || rounded < 0. || rounded > f64::from(u32::MAX) { return None; }
    Some(rounded as u32)
}

#[cfg(test)]
mod frame_tick_tests {
    use super::rounded_frame_tick;

    #[::core::prelude::v1::test]
    fn rejects_invalid_frame_positions_and_preserves_boundaries() {
        assert_eq!(rounded_frame_tick(1000, (25, 1), 0.), Some(0));
        assert_eq!(rounded_frame_tick(1000, (25, 1), 61.), Some(80));
        for raw in [f64::NAN, f64::INFINITY, -1., f64::from(u32::MAX) + 1.] {
            assert_eq!(rounded_frame_tick(1000, (25, 1), raw), None);
        }
        assert_eq!(rounded_frame_tick(1, (1, 1), f64::from(u32::MAX)), Some(u32::MAX));
        assert_eq!(rounded_frame_tick(0, (25, 1), 0.), None);
        assert_eq!(rounded_frame_tick(1000, (0, 1), 0.), None);
        assert_eq!(rounded_frame_tick(1000, (25, 0), 0.), None);
    }
}

fn track_buttons(
    timeline: &Timeline,
    row: usize,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    use gpui_kit::component::{Selectable, Sizable};
    let track = &timeline.tracks[row];
    let mut strip = div().flex().gap_1();
    for (key, label, saved) in [
        ("mute", if track.muted { "Unmute" } else { "Mute" }, track.muted),
        ("lock", if track.locked { "Unlock" } else { "Lock" }, track.locked),
    ] {
        let index = timeline.index.clone();
        let id = track.id.clone();
        let name = format!("{label} {}", track.name);
        let toggle = Button::new(SharedString::from(format!("work.video.track-toggle.{key}.{id}")))
            .label(label).xsmall().compact().w(px(63.))
            .selected(saved).toggled(saved)
            .accessibility_label(name.clone()).tooltip(name)
            .on_activate(busy, cx.listener(move |v, _, _, cx| {
                if v.work.busy || v.work.fenced || v.work.has_unsaved() { return; }
                let Some((_, _, doc)) = &v.work.selected else { return; };
                let Some(t) = doc.controls.timeline.as_ref().filter(|t| Arc::ptr_eq(&t.index, &index))
                    else { return; };
                if v.work.objects.as_ref().and_then(|panel| panel.timeline.as_ref()).is_none() { return; }
                let setting = if key == "mute" {
                    TrackSetting::Muted(!saved)
                } else {
                    TrackSetting::Locked(!saved)
                };
                let op = Change::Track { id: id.clone(), setting };
                if op.permitted(t, doc.controls.timebase) {
                    v.work.apply_direct(v.saved.inputs.work_package(),
                        DirectEdit::Manage(Action::Timeline(op)), "Track change saved", cx);
                }
            }));
        strip = strip.child(toggle);
    }
    strip
}

pub(super) fn render(
    form: &Form,
    timeline: &Timeline,
    tb: u64,
    preview: Option<u32>,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let scale = form.zoom / tb as f32;
    let end = (timeline.end as f32 / tb as f32).max(10.);
    let scroll = &form.rail;
    let left = -f32::from(scroll.offset().x);
    let top = -f32::from(scroll.offset().y);
    let measured = f32::from(scroll.bounds().size.width);
    let viewport = if measured > 0. { measured } else { 900. };
    let width = (end * form.zoom + LABEL).max(600.) + LABEL;
    let mut sheet = div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(RULER + TRACK * timeline.tracks.len() as f32));
    let step = (70. / form.zoom).ceil().max(1.);
    let first = (left / form.zoom / step).floor() as usize;
    for marker in first..first.saturating_add(300) {
        let time = marker as f32 * step;
        let x = LABEL + time * form.zoom;
        if time > end + step || x > left + viewport + 120. {
            break;
        }
        sheet = sheet.child(
            div()
                .absolute()
                .left(px(x))
                .top_0()
                .child(format!("{time}s")),
        );
    }
    let first_row = (((top - RULER) / TRACK).floor() as isize).saturating_sub(2);
    let last_row = (((top + HEIGHT - RULER) / TRACK).ceil() as isize).saturating_add(2);
    for i in 0..timeline.tracks.len() {
        if (first_row..=last_row).contains(&(i as isize)) {
            sheet = sheet.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(RULER + TRACK * i as f32))
                    .h(px(TRACK - 1.))
                    .w(px(width))
                    .bg(rgb(0x212936)),
            );
        }
    }
    // Ruler and empty track space share the same clock and snap threshold.
    // Resolve the live scroll offset when the event arrives, not at paint.
    let index = timeline.index.clone();
    sheet = sheet.child(
        div()
            .absolute()
            .left(px(LABEL))
            .top_0()
            .w(px(width - LABEL))
            .h(px(RULER + TRACK * timeline.tracks.len() as f32))
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(move |v, e: &gpui_kit::MouseDownEvent, window, cx| {
                    if busy || v.work.busy || v.work.fenced || v.work.has_unsaved() {
                        return;
                    }
                    let Some(f) = v.work.objects.as_ref().and_then(|p| p.timeline.as_ref()) else {
                        return;
                    };
                    let point = e.position - f.rail.bounds().origin;
                    if !f32::from(point.x).is_finite() || !f32::from(point.y).is_finite()
                        || f32::from(point.x) < LABEL {
                        return;
                    }
                    let x = f32::from(point.x - f.rail.offset().x) - LABEL;
                    let y = f32::from(point.y - f.rail.offset().y) - RULER;
                    // Even the empty part of a clip or a trim handle starts a drag.
                    // Preserve that gesture on overlapping and locked tiles too.
                    if y >= 0. && (4.0..TRACK - 4.).contains(&(y % TRACK)) {
                        let row = (y / TRACK).floor() as usize;
                        let scale = f.zoom / tb as f32;
                        if index.entries().iter().any(|clip| {
                            let start = clip.start as f32 * scale;
                            clip.track == row
                                && x >= start
                                && x < start + (clip.duration as f32 * scale).max(10.)
                        }) {
                            return;
                        }
                    }
                    let raw = f64::from(x.max(0.)) * tb as f64 / f64::from(f.zoom);
                    let threshold = if f.snap {
                        8. * tb as f64 / f64::from(f.zoom)
                    } else {
                        0.
                    };
                    let Some(t) = v
                        .work
                        .selected
                        .as_ref()
                        .and_then(|(_, _, doc)| doc.controls.timeline.as_ref())
                    else {
                        return;
                    };
                    if !Arc::ptr_eq(&index, &t.index) {
                        return;
                    }
                    let Some(tick) = snapped(t, tb, raw, threshold, None) else { return; };
                    let tick = tick.min(t.end);
                    range::seek_tick(v, &index, tick, window, cx);
                }),
            ),
    );
    let mut available = 240 - usize::from(form.clip.is_some());
    let mut hidden = 0;
    for entry in timeline.index.entries() {
        let x = entry.start as f32 * scale;
        let w = (entry.duration as f32 * scale).max(10.);
        let selected = form.clip.as_deref() == Some(entry.id.as_str());
        if !selected {
            if !(first_row..=last_row).contains(&(entry.track as isize))
                || x + w <= (left - 120.).max(0.)
                || x >= left + (viewport - LABEL).max(1.) + 120.
            {
                continue;
            }
            if available == 0 {
                hidden += 1;
                continue;
            }
            available -= 1;
        }
        let id = entry.id.clone();
        let page = entry.page;
        let mut select = Button::new(SharedString::from(format!("work.video.rail.{id}")))
            .label(entry.label.clone());
        if selected { select = select.track_focus(&form.rail_focus); }
        let select_index = timeline.index.clone();
        let mut tile = div()
            .id(SharedString::from(format!("work.video.tile.{id}")))
            .absolute()
            .left(px(LABEL + x))
            .top(px(RULER + TRACK * entry.track as f32 + 4.))
            .w(px(w))
            .h(px(TRACK - 8.))
            .overflow_hidden()
            .bg(rgb(if selected { 0x33568c } else { 0x324358 }))
            .child(select.on_activate(busy, cx.listener(move |v, _, window, cx| {
                if v.work.selected.as_ref().and_then(|(_, _, doc)| doc.controls.timeline.as_ref())
                    .is_some_and(|t| Arc::ptr_eq(&t.index, &select_index))
                {
                    jump(v, &id, page, window, cx);
                }
            })));
        if let Some(frame) = form
            .rail_peaks
            .iter()
            .find(|f| Some(f.asset_id.as_str()) == entry.asset.as_deref())
        {
            let frame = frame.clone();
            let start = f64::from(entry.source_in) / tb as f64;
            let span = f64::from(entry.duration) * entry.speed / tb as f64;
            tile = tile.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(15.))
                    .h(px(16.))
                    .id(SharedString::from(format!(
                        "work.video.rail.peaks.{}",
                        entry.id
                    )))
                    .role(Role::Image)
                    .aria_label("Source waveform across clip interval")
                    .child(
                        gpui_kit::canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let height = f32::from(bounds.size.height);
                                let columns = (f32::from(bounds.size.width).ceil() as usize).clamp(1, 200);
                                let width = f32::from(bounds.size.width) / columns as f32;
                                for i in 0..columns {
                                    let from = start + span * i as f64 / columns as f64;
                                    let until = start + span * (i + 1) as f64 / columns as f64;
                                    let Some(peak) = waveform::peak(&frame, from, until) else { break; };
                                    let h = peak.min(1.) * height * 0.88;
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(
                                                bounds.origin.x + px(i as f32 * width),
                                                bounds.origin.y + px((height - h) * 0.5),
                                            ),
                                            gpui_kit::size(px(width.max(1.)), px(h.max(1.))),
                                        ),
                                        rgb(0x6ee7b7),
                                    ));
                                }
                            },
                        )
                        .size_full(),
                    ),
            );
        }
        if !busy && !timeline.tracks[entry.track].locked {
            let drag = ClipDrag {
                owner: cx.weak_entity(),
                index: timeline.index.clone(),
                id: entry.id.clone(),
                page,
                gesture: Gesture::Move,
            };
            let move_key = drag.clone();
            tile = tile
                .on_drag(drag.clone(), drag_label)
                .on_key_down(cx.listener(move |v, key, w, cx| nudge(v, &move_key, key, w, cx)));
            for (start, gesture) in [(true, Gesture::Start), (false, Gesture::End)] {
                let edge_key = ClipDrag {
                    gesture,
                    ..drag.clone()
                };
                let tick = if start { entry.start } else { entry.start.saturating_add(entry.duration) };
                let mut handle = div()
                    .id(SharedString::from(format!(
                        "work.video.edge.{}.{start}",
                        entry.id
                    )))
                    .absolute()
                    .focusable()
                    .tab_stop(true)
                    .role(Role::Slider)
                    .aria_orientation(gpui_kit::accesskit::Orientation::Horizontal)
                    .aria_value(format!("{} s", seconds(tick, tb)))
                    .aria_numeric_value(f64::from(tick) / tb as f64)
                    .aria_numeric_value_step(f64::from(timeline.frame_rate.1) / f64::from(timeline.frame_rate.0))
                    .aria_min_numeric_value(f64::from(if start { entry.start } else { entry.start.saturating_add(1) }) / tb as f64)
                    .aria_max_numeric_value(if start { f64::from(entry.start.saturating_add(entry.duration).saturating_sub(1)) / tb as f64 }
                        else { f64::from(tick) / tb as f64 })
                    .aria_label(format!(
                        "Trim {} {}",
                        if start { "start" } else { "end" },
                        entry.label
                    ))
                    .on_key_down(cx.listener(move |v, key, w, cx| nudge(v, &edge_key, key, w, cx)))
                    .bottom_0()
                    .h(px(15.))
                    .w(px((w / 2.).min(14.)))
                    .bg(rgb(0x7386a5))
                    .on_drag(
                        ClipDrag {
                            gesture,
                            ..drag.clone()
                        },
                        drag_label,
                    );
                for (action, direction) in [(AccessibleAction::Increment, 1), (AccessibleAction::Decrement, -1), (AccessibleAction::SetValue, 0)] {
                    let edge = ClipDrag { gesture, ..drag.clone() };
                    let owner = edge.owner.clone();
                    handle = handle.on_a11y_action(action, move |data, window, cx| {
                        if !window.is_visible() || !window.is_window_active() { return; }
                        let requested = if direction == 0 {
                            let Some(gpui_kit::accesskit::ActionData::NumericValue(n)) = data else { return };
                            Some(*n)
                        } else { None };
                        let _ = owner.update(cx, |view, cx| adjust_edge(view, &edge, direction, requested, window, cx));
                    });
                }
                tile = tile.child(if start {
                    handle.left_0()
                } else {
                    handle.right_0()
                });
            }
        }
        sheet = sheet.child(tile);
    }
    for (i, tick) in form.marks.iter().enumerate() {
        if let Some(tick) = tick {
            sheet = sheet.child(
                div().absolute().left(px(LABEL + *tick as f32 * scale))
                    .top(px(RULER)).bottom_0().w(px(2.))
                    .bg(rgb(if i == 0 { 0x47cbb4 } else { 0xf2819e })),
            );
        }
    }
    let seconds = form.scrub.as_ref().map(|drag| drag.tick)
        .or_else(|| range::clock(form, tb, timeline.end, cx))
        .or(preview)
        .map(|tick| tick as f32 / tb as f32)
        .unwrap_or(0.);
    if seconds.is_finite() && seconds >= 0. {
        sheet = sheet.child(
            div()
                .absolute()
                .left(px(LABEL + seconds * form.zoom))
                .top(px(RULER))
                .bottom_0()
                .w(px(1.))
                .bg(rgb(0xf59e0b)),
        );
    }
    // Paint the frozen column last so labels stay readable when clips scroll
    // behind them. Wheel input still belongs to the surrounding scroll view.
    for (i, track) in timeline.tracks.iter().enumerate() {
        if (first_row..=last_row).contains(&(i as isize)) {
            sheet = sheet.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(RULER + TRACK * i as f32))
                    .h(px(TRACK - 1.))
                    .w(px(LABEL))
                    .overflow_hidden()
                    .block_mouse_except_scroll()
                    .bg(rgb(0x1c2433))
                    .p_2()
                    .flex().flex_col().gap_1()
                    .child(div().text_sm().truncate().child(track.name.clone()))
                    .child(track_buttons(timeline, i, busy, cx)),
            );
        }
    }
    let mut tools = div().flex().flex_wrap().gap_2();
    let selected = timeline
        .index
        .entries()
        .iter()
        .find(|e| Some(e.id.as_str()) == form.clip.as_deref());
    for (key, label, target) in [
        (
            "selected",
            "Show selected clip",
            selected.map(|e| {
                (
                    (e.start as f32 * scale - (viewport - LABEL) / 3.).max(0.),
                    (RULER + e.track as f32 * TRACK - TRACK).max(0.),
                )
            }),
        ),
        (
            "playhead",
            "Show playhead",
            Some(((seconds * form.zoom - 100.).max(0.), top)),
        ),
    ] {
        tools = tools.child(
            Button::new(SharedString::from(format!("work.video.locate.{key}")))
                .label(label)
                .on_activate(
                    target.is_none(),
                    cx.listener(move |v, _, window, cx| {
                        if let (Some(f), Some((x, y))) = (active(v), target) {
                            f.rail.set_offset(point(px(-x), px(-y)));
                            if key == "selected" { f.rail_focus.focus(window, cx); }
                            cx.notify();
                        }
                    }),
                ),
        );
    }
    tools = tools.child(
        Button::new("work.video.snap")
            .label(if form.snap {
                "Turn snapping off"
            } else {
                "Turn snapping on"
            })
            .on_activate(
                false,
                cx.listener(|v, _, _, cx| {
                    if let Some(f) = active(v) {
                        f.snap = !f.snap;
                        cx.notify();
                    }
                }),
            ),
    );
    for (key, label, zoom) in [
        ("out", "Zoom out", form.zoom / 1.5),
        ("in", "Zoom in", form.zoom * 1.5),
        ("fit", "Fit timeline", (viewport - 170.) / end),
    ] {
        tools = tools.child(
            Button::new(SharedString::from(format!("work.video.zoom.{key}")))
                .label(label)
                .on_activate(
                    false,
                    cx.listener(move |v, _, _, cx| {
                        if let Some(f) = active(v) {
                            f.zoom = zoom.clamp(0.1, 250.);
                            cx.notify();
                        }
                    }),
                ),
        );
    }
    let mut panel = div().flex().flex_col().gap_2().child(tools).child(
        div()
            .id("work.video.rail")
            .role(Role::Group)
            .aria_label("Video timeline")
            .w_full()
            .h(px(HEIGHT))
            .overflow_scroll()
            .track_scroll(scroll)
            .on_drop(cx.listener(move |v, d: &ClipDrag, window, cx| {
                if busy || d.owner.upgrade().is_none_or(|owner| owner.entity_id() != cx.entity().entity_id()) {
                    return;
                }
                if let Ok((edit, _)) = d.proposal(v, window.mouse_position()) {
                    jump_and_edit(v, &d.id, d.page, Some(edit), window, cx);
                }
            }))
            .on_scroll(cx.listener(|_, _, window, cx| {
                let view = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    let _ = view.update(cx, |_, cx| cx.notify());
                });
            }))
            .child(sheet),
    );
    if hidden > 0 {
        panel = panel.child(format!(
            "{hidden} overlapping clips hidden. Use Find timeline clip to select them."
        ));
    }
    panel
}
