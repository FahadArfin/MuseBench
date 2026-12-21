use super::*;
use musebench_core::work::creative_edit::controls::timeline::{Clip, index::ClipIndex};
use std::{cell::Cell, rc::Rc};
use musebench_core::work::waveform::{Recipe, Waveform};
use musebench_platform::ordinary_profile::WorkSaveError;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct State {
    active: Arc<AtomicBool>,
    clip: String,
    status: String,
}
impl State {
    fn status_for(&self, clip: &str) -> Option<&str> {
        (self.clip == clip).then_some(self.status.as_str())
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}

fn request(
    view: &mut OrdinaryStartupView,
    clip: &str,
    index: &Arc<ClipIndex>,
    recipe: Recipe,
    cx: &mut Context<OrdinaryStartupView>,
) {
    if view.work.busy || view.work.fenced || view.work.has_unsaved() {
        return;
    }
    let Some((item, revision, doc)) = &view.work.selected else {
        return;
    };
    if !doc
        .controls
        .timeline
        .as_ref()
        .filter(|t| Arc::ptr_eq(index, &t.index))
        .and_then(|t| t.clip(clip))
        .is_some_and(|c| matches!(c.kind.as_str(), "audio" | "video"))
    {
        return;
    }
    let (item, revision, clip) = (item.clone(), *revision, clip.to_owned());
    let Some(form) = active(view) else {
        return;
    };
    if form.clip.as_deref() != Some(&clip) {
        return;
    }
    let token = Arc::new(AtomicBool::new(true));
    form.waveform_drag = None;
    form.waveform = Some(State {
        active: token.clone(),
        clip: clip.clone(),
        status: "Decoding waveform…".into(),
    });
    let owner = view.work.owner.clone();
    let job = surface_preview::VisualJob::from_counter(view.work.visual_jobs.clone());
    let worker = token.clone();
    let requested_clip = clip.clone();
    let task = cx.background_executor().spawn(async move {
        let _job = job;
        let live = || worker.load(Ordering::Acquire);
        if !live() { return Err(WorkSaveError::Rejected); }
        // A waveform is optional. Do not wait behind a save or export that
        // owns the Work controller, including after this view is dropped.
        let guard = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
        guard
            .as_ref()
            .ok_or(WorkSaveError::Rejected)?
            .read_video_waveform_stream(
                &item,
                revision,
                &clip,
                recipe,
                live,
                |file, media, bytes, recipe| {
                    crate::work_document_export::waveform::decode_file(
                        file, media, bytes, recipe, &live,
                    )
                    .map_err(|_| WorkSaveError::Compatibility)
                },
            )
    });
    cx.spawn(async move |view, cx| {
        let result = task.await;
        let _ = view.update(cx, |v, cx| {
            let result = result.ok().filter(|frame| {
                v.work.selected.as_ref().is_some_and(|(id, rev, doc)| {
                    frame.matches(id, *rev, &requested_clip)
                        && doc.controls.timeline.as_ref().is_some_and(|t| t.accepts_waveform(frame))
                })
            });
            let Some(form) = active(v) else {
                return;
            };
            let Some(state) = form
                .waveform
                .as_mut()
                .filter(|s| Arc::ptr_eq(&s.active, &token))
            else {
                return;
            };
            let Some(frame) = result else {
                state.status = "Waveform unavailable for the selected media.".into();
                cx.notify();
                return;
            };
            // Show this recipe on every cut of the same verified source.
            form.rail_peaks.retain(|old| old.asset_id != frame.asset_id);
            if form.rail_peaks.len() >= 32 { form.rail_peaks.pop_front(); }
            form.rail_peaks.push_back(Arc::new(frame));
            form.waveform = None;
            form.waveform_drag = None;
            cx.notify();
        });
    }).detach();
    cx.notify();
}

pub(super) struct Drag {
    bounds: Bounds<Pixels>,
    first: u32,
    last: u32,
}

impl Drag {
    fn marks(&self) -> [Option<u32>; 2] {
        [Some(self.first.min(self.last)), Some(self.first.max(self.last))]
    }
}

pub(super) fn sync(f: &mut Form, t: &Timeline, window: &Window) {
    if f.waveform_index.upgrade().is_none_or(|index| !Arc::ptr_eq(&index, &t.index)) {
        f.waveform_index = Arc::downgrade(&t.index);
        f.rail_peaks.retain(|frame| t.accepts_waveform(frame));
        f.waveform_drag = None;
        f.waveform = None;
    }
    if !f.waveform_focus.is_focused(window) || !window.is_window_active() {
        f.waveform_drag = None;
    }
}

fn cached<'a>(form: &'a Form, t: &Timeline, clip: &str) -> Option<&'a Arc<Waveform>> {
    let source = t.index.entries().iter().find(|entry| entry.id == clip)?.asset.as_ref()?;
    form.rail_peaks.iter().find(|frame| &frame.asset_id == source)
}

// A display column covers an interval, not just its first sample. Preserve
// short transients when a long clip is zoomed out. Never stretch a truncated
// decode to fill the remainder of a recording.
pub(super) fn peak(frame: &Waveform, start: f64, end: f64) -> Option<f32> {
    let data = &frame.decoded;
    if start >= data.duration_seconds || start >= end { return None; }
    let scale = data.peaks.len() as f64 / data.duration_seconds;
    let from = (start * scale).floor() as usize;
    let until = (end.min(data.duration_seconds) * scale).ceil() as usize;
    let slice = data.peaks.get(from..until.min(data.peaks.len()))?;
    slice.iter().copied().reduce(f32::max)
}

#[derive(Clone)]
struct Selection {
    index: Arc<ClipIndex>,
    clip: String,
    frame: Arc<Waveform>,
}

impl Selection {
    fn current<'a>(&self, v: &'a OrdinaryStartupView) -> Option<(&'a Timeline, &'a Clip)> {
        if v.work.busy || v.work.fenced || v.work.has_unsaved() { return None; }
        let (id, rev, doc) = v.work.selected.as_ref()?;
        if self.frame.item != *id || self.frame.revision != *rev { return None; }
        let t = doc.controls.timeline.as_ref().filter(|t| Arc::ptr_eq(&t.index, &self.index))?;
        let f = v.work.objects.as_ref()?.timeline.as_ref()?;
        if f.clip.as_ref() != Some(&self.clip) || !Arc::ptr_eq(&self.frame, cached(f, t, &self.clip)?) {
            return None;
        }
        Some((t, t.clip(&self.clip)?))
    }

    fn tick(&self, v: &OrdinaryStartupView, b: Bounds<Pixels>, p: Point<Pixels>, tb: u64) -> Option<u32> {
        let (t, clip) = self.current(v)?;
        let x = f64::from(f32::from(p.x - b.origin.x));
        let width = f64::from(f32::from(b.size.width)).max(1.);
        let end = clip.start + clip.duration;
        if x <= 0. { return Some(clip.start); }
        if x >= width { return Some(end); }
        let position = clip.start + (x / width * f64::from(clip.duration)).round() as u32;
        Some(t.frame_at(position, tb).clamp(clip.start, end))
    }
}

pub(super) fn controls(
    form: &Form, t: &Timeline, clip: &Clip, tb: u64, busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut panel = div().flex().flex_col().gap_2();
    let mut buttons = div().flex().gap_2().flex_wrap();
    for (i, (recipe, label)) in [
        (Recipe::ManagedMono, "Read waveform from media"),
        (Recipe::SourceFirstChannel, "Read first-channel waveform"),
    ].into_iter().enumerate() {
        let id = clip.id.clone();
        let index = t.index.clone();
        buttons = buttons.child(Button::new(("work.clip.waveform.read", i))
            .label(label).on_activate(busy, cx.listener(move |v, _, _, cx| request(v, &id, &index, recipe, cx))));
    }
    panel = panel.child(buttons);
    let frame = cached(form, t, &clip.id);
    let message = form.waveform.as_ref().and_then(|state| state.status_for(&clip.id)).map(str::to_owned).or_else(|| {
        let data = &frame?.decoded;
        let name = match data.recipe {
            Recipe::SourceFirstChannel => "Source first channel",
            Recipe::ManagedMono => "Managed mono",
        };
        let partial = if data.truncated { " · partial source" } else { "" };
        Some(format!("{name} waveform · {} peaks · {:.3} seconds{partial}", data.peaks.len(), data.duration_seconds))
    });
    if let Some(message) = message {
        panel = panel.child(div().id("work.clip.waveform.status").role(Role::Status)
            .aria_label(message.clone()).child(message));
    }
    let Some(frame) = frame else { return panel; };
    let source = f64::from(clip.source_in) / tb as f64;
    let span = f64::from(clip.duration) * clip.speed / tb as f64;
    let data = &frame.decoded;
    panel = panel.child(format!("Selected source interval · {:.3}–{:.3} s at {}×",
        source, source + span, clip.speed));
    if source >= data.duration_seconds {
        return panel.child(format!("The decoded waveform ends at {:.3} s, before this clip starts.", data.duration_seconds));
    }
    if source + span > data.duration_seconds {
        panel = panel.child(format!("Waveform coverage ends at {:.3} s of source audio. The shaded area has no decoded peaks.",
            data.duration_seconds));
    }
    let selection = Selection { index: t.index.clone(), clip: clip.id.clone(), frame: frame.clone() };
    let marks = form.waveform_drag.as_ref().map(Drag::marks).unwrap_or(form.marks);
    let marker = |m: Option<u32>| m.map(|n| format!("{} s", seconds(n, tb))).unwrap_or_else(|| "unset".into());
    let mut status = format!("Timeline in {} · out {} · ripple {}", marker(marks[0]), marker(marks[1]),
        if form.ripple { "on" } else { "off" });
    if let [Some(a), Some(b)] = marks {
        status.push_str(&format!(" · {} s selected", seconds(b.saturating_sub(a), tb)));
    }
    let measured = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let gain = t.track(&clip.track).filter(|tr| !tr.muted && !clip.muted)
        .map_or(0., |tr| tr.gain * clip.gain);
    let playhead = range::clock(form, tb, t.end, cx);
    let chart = plot(frame.clone(), clip.clone(), gain, (source, span), marks,
        playhead, measured.clone());
    let mut graph = div().id("work.clip.waveform.edit")
        .track_focus(&crate::accessibility::tab_target(&form.waveform_focus, !busy)).role(Role::Slider)
        .aria_orientation(gpui_kit::accesskit::Orientation::Horizontal)
        .aria_label("Mark a range on the clip waveform")
        .aria_value(format!("Timeline playhead {} · {status}", marker(playhead)))
        .aria_min_numeric_value(0.).aria_max_numeric_value(f64::from(t.end) / tb as f64)
        .aria_numeric_value(f64::from(playhead.unwrap_or(0)) / tb as f64)
        .aria_numeric_value_step(f64::from(t.frame_rate.1) / f64::from(t.frame_rate.0))
        .aria_description("Left and right move one frame. I marks the start, O the end and Escape clears the marks. Click to seek or drag to mark a range.")
        .w_full().h(px(84.)).bg(rgb(0x161d2b))
        .child(div().id("work.clip.waveform.plot").role(Role::Image)
            .aria_label("Decoded audio waveform").size_full().child(chart));
    if !busy {
        let target = selection.clone();
        graph = bind(graph, measured, selection, tb, cx);
        graph = scrub::accessible_playhead(graph, t, tb, move |v| target.current(v).is_some(), cx);
    } else {
        graph = graph.a11y_synthetic_children(|builder| builder.parent_node().set_disabled());
    }
    if gain > 1. {
        panel = panel.child("Red peaks may clip before ducking.");
    }
    panel.child(graph).child(status)
        .child("Click to seek or drag to mark a range. I and O set marks. Play marked timeline includes the other tracks.")
        .child("Keep and remove edit the whole clip and linked clips. Fades affect the selected clip’s audio.")
        .child(range::waveform_actions(form, t, tb, busy || form.waveform_drag.is_some(), cx))
}

fn plot(
    frame: Arc<Waveform>, clip: Clip, gain: f64, (source, span): (f64, f64),
    marks: [Option<u32>; 2], at: Option<u32>, layout: Rc<Cell<Option<Bounds<Pixels>>>>,
) -> impl gpui_kit::IntoElement {
    gpui_kit::canvas(move |b, _, _| layout.set(Some(b)), move |area, _, window, _| {
        let width = f32::from(area.size.width);
        let height = f32::from(area.size.height);
        if width <= 0. || height <= 0. { return; }
        let mut paint = |x: f32, y: f32, w: f32, h: f32, color: u32| {
            window.paint_quad(fill(Bounds::new(
                area.origin + point(px(x), px(y)), gpui_kit::size(px(w), px(h))), rgb(color)));
        };
        let x = |tick: u32| {
            let delta = tick.saturating_sub(clip.start).min(clip.duration);
            width * (f64::from(delta) / f64::from(clip.duration)) as f32
        };
        if let [Some(a), Some(b)] = marks {
            if b > a { paint(x(a), 0., x(b) - x(a), height, 0x263e60); }
        }
        let until = ((frame.decoded.duration_seconds - source) / span).clamp(0., 1.) as f32;
        if until < 1. { paint(until * width, 0., width * (1. - until), height, 0x3c3544); }
        let columns = (width.ceil() as usize).clamp(1, 1000);
        let step = width / columns as f32;
        for column in 0..columns {
            let a = column as f64 / columns as f64;
            let b = (column + 1) as f64 / columns as f64;
            let Some(peak) = peak(&frame, source + a * span, source + b * span) else { break; };
            let h = (height * 0.9 * peak.min(1.)).max(1.);
            let duration = f64::from(clip.duration);
            let local = duration * (a + b) * 0.5;
            let fade = |time: f64, ticks: u32| if ticks == 0 { 1. } else { (time / f64::from(ticks)).min(1.) };
            let level = gain * fade(local, clip.fade_in) * fade(duration - local, clip.fade_out);
            let color = if gain == 0. { 0x8794a6 } else if f64::from(peak) * level > 1. { 0xfb7185 } else { 0x86efac };
            paint(column as f32 * step, (height - h) / 2., step.max(1.), h, color);
        }
        for (tick, color) in marks.into_iter().zip([0x47cbb4, 0xf2819e]) {
            if let Some(tick) = tick {
                paint(x(tick).min((width - 2.).max(0.)), 0., 2., height, color);
            }
        }
        if let Some(tick) = at.filter(|tick| (clip.start..=clip.start + clip.duration).contains(tick)) {
            paint(x(tick).min((width - 2.).max(0.)), 0., 2., height, 0xffd17d);
        }
    }).size_full()
}

fn bind(
    chart: Stateful<Div>, layout: Rc<Cell<Option<Bounds<Pixels>>>>, selection: Selection,
    tb: u64, cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let measure = layout.clone();
    let down = selection.clone();
    let moving = selection.clone();
    let release = selection.clone();
    let finish = move |v: &mut OrdinaryStartupView, e: &MouseUpEvent, w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>| {
        let Some(f) = active(v) else { return; };
        let Some(mut drag) = f.waveform_drag.take() else { return; };
        cx.notify();
        if !w.is_window_active() || !f.waveform_focus.is_focused(w)
            || layout.get() != Some(drag.bounds) { return; }
        let Some(tick) = release.tick(v, drag.bounds, e.position, tb) else { return; };
        drag.last = tick;
        if drag.first == drag.last {
            range::seek_tick(v, &release.index, tick, w, cx);
        } else if let Some(f) = active(v) {
            f.marks = drag.marks();
        }
    };
    chart
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, w, cx| {
            let Some(bounds) = measure.get() else { return; };
            let Some(first) = down.tick(v, bounds, e.position, tb) else { return; };
            let Some(f) = active(v) else { return; };
            f.waveform_focus.focus(w, cx);
            f.waveform_drag = Some(Drag { bounds, first, last: first });
            cx.stop_propagation();
            cx.notify();
        }))
        .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
            if !e.dragging() { return; }
            let Some(bounds) = active(v).and_then(|f| f.waveform_drag.as_ref()).map(|drag| drag.bounds) else { return; };
            let Some(tick) = moving.tick(v, bounds, e.position, tb) else { return; };
            if let Some(drag) = active(v).and_then(|f| f.waveform_drag.as_mut()) {
                drag.last = tick;
                cx.notify();
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(finish.clone()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
            if selection.current(v).is_none() { return; }
            if let Some(f) = active(v).filter(|f| f.waveform_drag.is_some()) {
                if e.keystroke.key.as_str() == "escape" { f.waveform_drag = None; cx.notify(); }
                cx.stop_propagation();
                return;
            }
            if !matches!(e.keystroke.key.as_str(), "delete" | "backspace") {
                range::shortcut(v, &selection.index, e, w, cx);
            }
        }))
}

#[cfg(test)]
mod waveform_status_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn pending_status_is_shown_only_for_its_requested_clip() {
        let token = Arc::new(AtomicBool::new(true));
        let state = State { active: token.clone(), clip: "first".into(), status: "Decoding waveform…".into() };
        assert_eq!(state.status_for("first"), Some("Decoding waveform…"));
        assert_eq!(state.status_for("second"), None);
        drop(state);
        assert!(!token.load(Ordering::Acquire));
    }
}
