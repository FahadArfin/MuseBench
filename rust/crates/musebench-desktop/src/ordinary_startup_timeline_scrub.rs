//! The editor has one playhead. Selecting a clip only loads its start field.
use super::*;
use musebench_core::work::creative_edit::controls::timeline::index::ClipIndex;
use std::{cell::Cell, rc::Rc};

pub(super) struct Drag {
    index: Arc<ClipIndex>,
    bounds: Bounds<Pixels>,
    pub(super) tick: u32,
}

impl Form {
    pub(super) fn set_playhead(
        &mut self, tick: u32, end: u32, tb: u64, window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        // Out marks can equal the exclusive end, even though the image reader
        // displays the last included tick. Keep that end for subsequent edits.
        self.observed_frame = end.checked_sub(1).map(|last| tick.min(last));
        let value = seconds(tick, tb);
        if self.seconds.read(cx).value().as_ref() != value.as_str() {
            self.seconds.update(cx, |i, cx| i.set_value(value, window, cx));
        }
    }

    pub(super) fn sync_playhead(
        &mut self, t: &Timeline, tb: u64, preview: Option<u32>, window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.scrub.as_ref().is_some_and(|d| !Arc::ptr_eq(&d.index, &t.index)
            || !self.scrub_focus.is_focused(window) || !window.is_window_active())
        {
            self.scrub = None;
        }
        let changed = self.observed_frame != preview;
        let shorter = t.end < self.last_end;
        self.observed_frame = preview;
        self.last_end = t.end;
        if self.seconds.read(cx).focus_handle(cx).is_focused(window) { return; }
        if shorter && preview.is_none_or(|at| at == t.end.saturating_sub(1))
            && range::clock(self, tb, u32::MAX, cx).is_some_and(|at| at > t.end)
        {
            self.set_playhead(t.end, t.end, tb, window, cx);
        } else if let Some(at) = preview.filter(|_| changed) {
            self.set_playhead(at, t.end, tb, window, cx);
        }
    }
}

fn tick_at(b: Bounds<Pixels>, p: Point<Pixels>, t: &Timeline, tb: u64) -> u32 {
    let x = f32::from(p.x - b.origin.x) - 7.;
    let w = (f32::from(b.size.width) - 14.).max(1.);
    if x >= w { return t.end; }
    let tick = (f64::from(x.max(0.)) * f64::from(t.end) / f64::from(w)).round() as u32;
    t.frame_at(tick, tb).min(t.end)
}

fn current<'a>(v: &'a OrdinaryStartupView, index: &Arc<ClipIndex>) -> Option<&'a Timeline> {
    if v.work.busy || v.work.fenced || v.work.has_unsaved() { return None; }
    v.work.selected.as_ref()?.2.controls.timeline.as_ref().filter(|t| Arc::ptr_eq(&t.index, index))
}

pub(super) fn slider(
    f: &Form, t: &Timeline, tb: u64, at: Option<u32>, busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let end = t.end;
    let cursor = f.scrub.as_ref().map(|d| d.tick).or(at).unwrap_or(0);
    let selection = f.clip.as_deref().and_then(|id| t.clip(id))
        .map(|clip| (clip.start, clip.start + clip.duration));
    let marks = f.marks;
    let measured = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let layout = measured.clone();
    let bar = gpui_kit::canvas(move |b, _, _| layout.set(Some(b)), move |b, _, w, _| {
        let width = (f32::from(b.size.width) - 14.).max(1.);
        let x = |tick: u32| 7. + width * (f64::from(tick) / f64::from(end)) as f32;
        let mut paint = |left: f32, top: f32, width: f32, height: f32, color: u32| {
            w.paint_quad(fill(Bounds::new(
                b.origin + point(px(left), px(top)), gpui_kit::size(px(width.max(1.)), px(height)),
            ), rgb(color)));
        };
        paint(7., 12., width, 4., 0x415069);
        paint(7., 12., x(cursor) - 7., 4., 0x7fb3f5);
        if let Some((a, z)) = selection { paint(x(a), 21., x(z) - x(a), 3., 0x7893bd); }
        for (tick, color) in marks.into_iter().zip([0x47cbb4, 0xf2819e]) {
            if let Some(tick) = tick { paint(x(tick) - 1., 3., 2., 22., color); }
        }
        paint(x(cursor) - 5., 6., 10., 16., 0xffd17d);
    }).size_full();
    let down = t.index.clone();
    let dragging = t.index.clone();
    let release_index = t.index.clone();
    let layout = measured.clone();
    let release = move |v: &mut OrdinaryStartupView, e: &MouseUpEvent, win: &mut Window,
        cx: &mut Context<OrdinaryStartupView>| {
        let Some(f) = active(v) else { return; };
        let Some(drag) = f.scrub.take() else { return; };
        cx.notify();
        if !win.is_window_active() || !f.scrub_focus.is_focused(win) { return; }
        if layout.get() != Some(drag.bounds) || !Arc::ptr_eq(&drag.index, &release_index) { return; }
        let Some(t) = current(v, &release_index) else { return; };
        let target = tick_at(drag.bounds, e.position, t, tb);
        range::seek_tick(v, &release_index, target, win, cx);
    };
    let keys = t.index.clone();
    let slider = div().id("work.video.seek").w_full().h(px(28.)).bg(rgb(0x162133))
        .track_focus(&crate::accessibility::tab_target(&f.scrub_focus, !busy)).role(Role::Slider)
        .aria_orientation(gpui_kit::accesskit::Orientation::Horizontal)
        .aria_label("Seek video").aria_value(format!("{} s", seconds(cursor, tb)))
        .aria_min_numeric_value(0.).aria_max_numeric_value(f64::from(end) / tb as f64)
        .aria_numeric_value(f64::from(cursor) / tb as f64)
        .aria_numeric_value_step(f64::from(t.frame_rate.1) / f64::from(t.frame_rate.0))
        .child(bar);
    if busy {
        return slider.a11y_synthetic_children(|builder| builder.parent_node().set_disabled());
    }
    let slider = slider
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, w, cx| {
            let Some(t) = current(v, &down) else { return; };
            let Some(bounds) = measured.get() else { return; };
            let tick = tick_at(bounds, e.position, t, tb);
            let Some(f) = active(v) else { return; };
            f.scrub_focus.focus(w, cx);
            f.scrub = Some(Drag { index: down.clone(), bounds, tick });
            cx.stop_propagation();
            cx.notify();
        }))
        .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
            if !e.dragging() { return; }
            let Some(t) = current(v, &dragging) else { return; };
            let Some(drag) = v.work.objects.as_ref().and_then(|p| p.timeline.as_ref())
                .and_then(|f| f.scrub.as_ref()) else { return; };
            let tick = tick_at(drag.bounds, e.position, t, tb);
            if let Some(drag) = active(v).and_then(|f| f.scrub.as_mut()) {
                drag.tick = tick;
                cx.notify();
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(release.clone()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(release))
        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
            if let Some(f) = active(v).filter(|f| f.scrub.is_some()) {
                if e.keystroke.key.as_str() == "escape" { f.scrub = None; cx.notify(); }
                cx.stop_propagation();
                return;
            }
            range::shortcut(v, &keys, e, w, cx);
        }));
    accessible_playhead(slider, t, tb, |_| true, cx)
}

// Both the overview and the waveform control one timeline playhead.
// A queued action must never move a newer selection or an active drag.
pub(super) fn accessible_playhead(
    mut slider: Stateful<Div>, t: &Timeline, tb: u64,
    valid: impl Fn(&OrdinaryStartupView) -> bool + 'static,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let end = t.end;
    let ready = Rc::new(move |v: &OrdinaryStartupView| {
        valid(v) && v.work.objects.as_ref().and_then(|p| p.timeline.as_ref())
            .is_some_and(|f| f.scrub.is_none() && f.waveform_drag.is_none())
    });
    for (action, forward) in [(AccessibleAction::Increment, true), (AccessibleAction::Decrement, false)] {
        let index = t.index.clone();
        let view = cx.weak_entity();
        let ready = ready.clone();
        slider = slider.on_a11y_action(action, move |_, w, cx| {
            if !w.is_visible() || !w.is_window_active() { return; }
            let _ = view.update(cx, |v, cx| {
                if ready(v) && current(v, &index).is_some() {
                    range::step(v, &index, forward, w, cx);
                }
            });
        });
    }
    let index = t.index.clone();
    let view = cx.weak_entity();
    slider.on_a11y_action(AccessibleAction::SetValue, move |data, w, cx| {
        if !w.is_visible() || !w.is_window_active() { return; }
        let Some(gpui_kit::accesskit::ActionData::NumericValue(seconds)) = data else { return; };
        if !(0.0..=f64::from(end) / tb as f64).contains(seconds) { return; }
        let requested = (*seconds * tb as f64).round() as u32;
        let _ = view.update(cx, |v, cx| {
            if !ready(v) { return; }
            let Some(t) = current(v, &index) else { return; };
            let at = if requested == end { end } else { t.frame_at(requested, tb).min(end) };
            range::seek_tick(v, &index, at, w, cx);
        });
    })
}
