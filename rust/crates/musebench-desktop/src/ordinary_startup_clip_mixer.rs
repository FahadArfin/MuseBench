//! A selected-clip control strip independent of timeline zoom. Dragging only
//! changes a local draft. Release submits one normal, revision-checked edit.
use super::*;
use musebench_core::work::creative_edit::controls::timeline::{Clip, index::ClipIndex};
use std::{cell::Cell, rc::Rc};
#[path = "ordinary_startup_clip_crossfade.rs"]
mod crossfade;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Knob { Level, FadeIn, FadeOut, Crossfade, Speed }

impl Knob {
    fn label(self) -> &'static str {
        match self {
            Self::Level => "Volume",
            Self::FadeIn => "Fade in",
            Self::FadeOut => "Fade out",
            Self::Crossfade => "Picture crossfade",
            Self::Speed => "Speed",
        }
    }

    fn shown(self, clip: &Clip) -> bool {
        match self {
            Self::Crossfade => clip.kind != "audio",
            _ => matches!(clip.kind.as_str(), "video" | "audio"),
        }
    }

    fn saved(self, clip: &Clip) -> f64 {
        match self {
            Self::Level => clip.gain,
            Self::Speed => clip.speed,
            Self::FadeIn => f64::from(clip.fade_in),
            Self::FadeOut => f64::from(clip.fade_out),
            Self::Crossfade => f64::from(clip.crossfade.unwrap_or(0)),
        }
    }

    fn position(self, value: f64, duration: f64) -> f64 {
        match self {
            Self::Level => value / 4.,
            Self::Speed => (value.log2() + 2.) / 4.,
            Self::FadeOut => 1. - value / duration,
            _ => value / duration,
        }.clamp(0., 1.)
    }

    fn read(self, fraction: f64, duration: f64) -> f64 {
        let p = fraction.clamp(0., 1.);
        match self {
            Self::Level => (p * 400.).round() / 100.,
            Self::Speed => ((4. * p - 2.).exp2() * 100.).round() / 100.,
            Self::FadeOut => ((1. - p) * duration).round(),
            _ => (p * duration).round(),
        }
    }

    fn adjust(self, value: f64, step: f64, frame: f64, duration: f64) -> f64 {
        match self {
            Self::Level => (value + step / 100.).clamp(0., 4.),
            Self::Speed => (value + step / 100.).clamp(0.25, 4.),
            _ => (value + step * frame).clamp(0., duration),
        }
    }

    // Keyboard and accessibility actions use the displayed value direction;
    // pointer position for fade-out remains reversed in position/read.
    fn keyboard_value(self, key: &str, value: f64, amount: f64, frame: f64, duration: f64) -> Option<f64> {
        match key {
            "left" => Some(self.adjust(value, -amount, frame, duration)),
            "right" => Some(self.adjust(value, amount, frame, duration)),
            "home" => Some(if self == Self::Speed { 0.25 } else { 0. }),
            "end" => Some(match self { Self::Level | Self::Speed => 4., _ => duration }),
            _ => None,
        }
    }

    fn op(self, value: f64, ripple: bool) -> Edit {
        match self {
            Self::Level => Edit::Gain(value),
            Self::Speed => Edit::Speed { speed: value, ripple },
            Self::FadeIn => Edit::Inspector(Setting::FadeIn(value as u32)),
            Self::FadeOut => Edit::Inspector(Setting::FadeOut(value as u32)),
            Self::Crossfade if value == 0. => Edit::Cut,
            Self::Crossfade => Edit::Crossfade(value as u32),
        }
    }

    fn display(self, value: f64, tb: u64) -> String {
        match self {
            Self::Level => format!("{:.0}%", value * 100.),
            Self::Speed => format!("{value:.2}×"),
            Self::Crossfade if value == 0. => "cut".into(),
            _ => format!("{} s", seconds(value as u32, tb)),
        }
    }
}

const SAMPLES: usize = 65;
type Curve = [f32; SAMPLES];

pub(super) struct Mixer {
    focus: FocusHandle,
    clip: Option<String>,
    mode: Option<Knob>,
    overlap: Option<usize>,
    choices: Option<(Arc<ClipIndex>, Vec<(usize, usize)>)>,
    draft: Option<(Bounds<Pixels>, f64)>,
    envelope: Option<(Arc<ClipIndex>, Arc<Curve>)>,
}

impl Mixer {
    pub(super) fn new(cx: &mut Context<OrdinaryStartupView>) -> Self {
        Self { focus: cx.focus_handle(), clip: None, mode: None, draft: None, envelope: None,
            overlap: None, choices: None }
    }

    pub(super) fn reset(&mut self) {
        self.draft = None;
        self.envelope = None;
        self.choices = None;
    }

    pub(super) fn select(&mut self, id: &str) {
        self.draft = None;
        if self.clip.as_deref() != Some(id) {
            self.clip = Some(id.to_owned());
            self.mode = None;
            self.envelope = None;
            self.overlap = None;
            self.choices = None;
        }
    }

    pub(super) fn sync(&mut self, t: &Timeline, id: Option<&str>) {
        let Some(c) = id.and_then(|id| t.clip(id)) else { self.reset(); return; };
        if !Knob::Level.shown(c) { self.overlap = None; }
        if self.overlap.is_some() {
            if self.choices.as_ref().is_none_or(|(index, _)| !Arc::ptr_eq(index, &t.index)) {
                self.choices = Some((t.index.clone(), t.audio_overlaps(&c.id)));
            }
            return;
        }
        self.choices = None;
        self.mode = self.mode.filter(|mode| mode.shown(c));
        if self.envelope.as_ref().is_some_and(|(index, _)| Arc::ptr_eq(index, &t.index)) { return; }
        self.reset();
        if self.mode.is_none() { return; }
        if !Knob::Level.shown(c) {
            self.envelope = Some((t.index.clone(), Arc::new([0.; SAMPLES])));
            return;
        }
        // Hold track gain, clip/track mute and the complete cross-page ducking
        // curve fixed while dragging. Scale and fades are applied in paint.
        let mut source = c.clone();
        source.gain = 1.;
        source.fade_in = 0;
        source.fade_out = 0;
        let points: Curve = std::array::from_fn(|i| {
            let tick = (u64::from(c.duration) * i as u64 / (SAMPLES - 1) as u64) as u32;
            let at = c.start + tick.min(c.duration.saturating_sub(1));
            t.gain_at(&source, at).unwrap_or_default() as f32
        });
        self.envelope = Some((t.index.clone(), Arc::new(points)));
    }
}

#[derive(Clone)]
struct Target {
    id: String,
    index: Arc<ClipIndex>,
    mode: Knob,
    value: f64,
    duration: f64,
}

impl Target {
    fn current(&self, v: &OrdinaryStartupView) -> bool {
        !v.work.busy && !v.work.fenced && !v.work.has_unsaved()
            && v.work.selected.as_ref().and_then(|(_, _, doc)| doc.controls.timeline.as_ref())
                .is_some_and(|t| Arc::ptr_eq(&self.index, &t.index))
            && v.work.objects.as_ref().and_then(|p| p.timeline.as_ref())
                .is_some_and(|f| f.clip.as_ref() == Some(&self.id) && f.mixer.mode == Some(self.mode))
    }

    fn read(&self, b: Bounds<Pixels>, p: Point<Pixels>) -> f64 {
        let x = f32::from(p.x - b.origin.x) - 7.;
        let width = (f32::from(b.size.width) - 14.).max(1.);
        self.mode.read(f64::from(x / width), self.duration)
    }

    fn save(&self, v: &mut OrdinaryStartupView, value: f64, cx: &mut Context<OrdinaryStartupView>) {
        if !self.current(v) { return; }
        let Some(f) = active(v) else { return; };
        f.mixer.draft = None;
        let ripple = f.ripple;
        cx.notify();
        if self.value != value {
            apply_rail_edit(v, &self.id, Some(self.mode.op(value, ripple)), cx);
        }
    }
}

fn chart(
    f: &Form, c: &Clip, mode: Knob, value: f64,
    layout: Rc<Cell<Option<Bounds<Pixels>>>>,
) -> impl gpui_kit::IntoElement {
    let duration = f64::from(c.duration);
    let cursor = mode.position(value, duration) as f32;
    let source = f.mixer.envelope.as_ref().map(|(_, p)| p.clone());
    let edited = |knob: Knob| if mode == knob { value } else { knob.saved(c) };
    let gain = edited(Knob::Level) as f32;
    let fade_in = (edited(Knob::FadeIn) / duration) as f32;
    let fade_out = (edited(Knob::FadeOut) / duration) as f32;
    let transition = (edited(Knob::Crossfade) / duration) as f32;
    gpui_kit::canvas(move |b, _, _| layout.set(Some(b)), move |b, _, win, _| {
        let w = (f32::from(b.size.width) - 14.).max(1.);
        let h = (f32::from(b.size.height) - 16.).max(1.);
        let at = |p: f32, y: f32| point(b.origin.x + px(7. + w * p), b.origin.y + px(8. + h * (1. - y)));
        let mut guides = PathBuilder::stroke(px(1.));
        for p in [0., 0.25, 0.5, 0.75, 1.] {
            guides.move_to(at(p, 0.));
            guides.line_to(at(p, 1.));
        }
        if let Ok(path) = guides.build() { win.paint_path(path, rgb(0x3f4b63)); }
        let mut shape = PathBuilder::stroke(px(2.));
        let mut color = 0x69e5bb;
        if mode == Knob::Crossfade {
            color = 0xc6b4ff;
            shape.move_to(at(0., if transition > 0. { 0. } else { 1. }));
            if transition > 0. { shape.line_to(at(transition, 1.)); }
            if transition < 1. { shape.line_to(at(1., 1.)); }
        } else if mode == Knob::Speed {
            color = 0x87b9ff;
            shape.move_to(at(0., 0.5));
            shape.line_to(at(1., 0.5));
        } else if let Some(samples) = &source {
            let fade = |at: f32, len: f32| if len > 0. { (at / len).clamp(0., 1.) } else { 1. };
            let curve: Curve = std::array::from_fn(|i| {
                let x = i as f32 / (SAMPLES - 1) as f32;
                samples[i] * gain * fade(x, fade_in) * fade(1. - x, fade_out)
            });
            let peak = curve.iter().copied().fold(1., f32::max);
            if peak > 1. { color = 0xff9b96; }
            for (i, &level) in curve.iter().enumerate() {
                let p = at(i as f32 / (SAMPLES - 1) as f32, level / peak);
                if i == 0 { shape.move_to(p); } else { shape.line_to(p); }
            }
        }
        if let Ok(path) = shape.build() { win.paint_path(path, rgb(color)); }
        win.paint_quad(fill(Bounds::new(at(cursor, 1.) - point(px(1.), px(0.)),
            gpui_kit::size(px(2.), px(h))), rgb(0xffd17d)));
        win.paint_quad(fill(Bounds::new(at(cursor, 0.5) - point(px(6.), px(6.)),
            gpui_kit::size(px(12.), px(12.))), rgb(0xffd17d)));
    }).size_full()
}

pub(super) fn controls(
    f: &Form, t: &Timeline, c: &Clip, tb: u64, busy: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let locked = busy || !t.group_editable(&c.id);
    let mut row = div().flex().flex_wrap().gap_2();
    for mode in [Knob::Level, Knob::FadeIn, Knob::FadeOut, Knob::Crossfade, Knob::Speed] {
        if !mode.shown(c) { continue; }
        let id = c.id.clone();
        let index = t.index.clone();
        let name = format!("{} · {}", mode.label(), mode.display(mode.saved(c), tb));
        row = row.child(Button::new(SharedString::from(format!("work.video.mixer.{mode:?}")))
            .label(name).on_activate(locked, cx.listener(move |v, _, w, cx| {
                if v.work.busy || v.work.fenced || v.work.has_unsaved()
                    || !v.work.selected.as_ref().and_then(|(_, _, doc)| doc.controls.timeline.as_ref())
                        .is_some_and(|t| Arc::ptr_eq(&t.index, &index)) { return; }
                let Some(f) = active(v).filter(|f| f.clip.as_ref() == Some(&id)) else { return; };
                f.mixer.draft = None;
                f.mixer.overlap = None;
                f.mixer.mode = (f.mixer.mode != Some(mode)).then_some(mode);
                if f.mixer.mode.is_some() { f.mixer.focus.focus(w, cx); }
                cx.notify();
            })));
    }
    if Knob::Level.shown(c) {
        row = crossfade::toggle(row, f, t, c, busy, cx);
    }
    let mut panel = div().flex().flex_col().gap_2().child(row);
    if let Some(choice) = f.mixer.overlap {
        return panel.child(crossfade::controls(f, t, c, choice, tb, busy, cx));
    }
    let Some(mode) = f.mixer.mode.filter(|m| !locked && m.shown(c)) else { return panel; };
    let target = Target {
        id: c.id.clone(), index: t.index.clone(), mode,
        value: mode.saved(c), duration: f64::from(c.duration),
    };
    let value = f.mixer.draft.map_or(target.value, |(_, draft)| draft);
    let hint = match mode {
        Knob::Speed => {
            let duration = if value == c.speed { Some(c.duration) } else { t.retimed_duration(c, value, tb) };
            let duration = duration.map(|n| format!("{} s", seconds(n, tb))).unwrap_or_else(|| "outside timeline".into());
            format!("0.25× to 4× · Length {duration} · Ripple {}", if f.ripple { "on" } else { "off" })
        }
        Knob::Crossfade => "Incoming picture opacity · Move left for a cut".into(),
        Knob::Level => "0% to 400% · Pink indicates potential clipping".into(),
        Knob::FadeIn => "Drag to where full volume begins".into(),
        Knob::FadeOut => "Drag to where the volume starts falling".into(),
    };
    let label = format!("{} {} · {hint}", mode.label(), mode.display(value, tb));
    let frame = (tb as f64 * f64::from(t.frame_rate.1) / f64::from(t.frame_rate.0)).round().max(1.);
    let bounds = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let measured = bounds.clone();
    let down = target.clone();
    let moving = target.clone();
    let release_target = target.clone();
    let read = measured.clone();
    let release = move |v: &mut OrdinaryStartupView, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
        if !release_target.current(v) { return; }
        let Some((b, _)) = active(v).and_then(|f| f.mixer.draft.take()) else { return; };
        if read.get() != Some(b) { cx.notify(); return; }
        release_target.save(v, release_target.read(b, e.position), cx);
    };
    // Expose the displayed units. Fade-out duration grows towards the left
    // on screen, but increasing its accessible value always adds time.
    let (low, high, step, scale) = match mode {
        Knob::Level => (0., 400., 1., 100.),
        Knob::Speed => (0.25, 4., 0.01, 1.),
        _ => (0., target.duration / tb as f64, frame / tb as f64, 1. / tb as f64),
    };
    let accessible = target.clone();
    let mut graph = div().id("work.video.mixer.slider").w_full().h(px(56.)).bg(rgb(0x162133))
        .track_focus(&crate::accessibility::tab_target(&f.mixer.focus, true)).role(Role::Slider).aria_label(label.clone())
        .aria_orientation(gpui_kit::accesskit::Orientation::Horizontal)
        .aria_value(mode.display(value, tb)).aria_numeric_value((value * scale).clamp(low, high))
        .aria_min_numeric_value(low).aria_max_numeric_value(high).aria_numeric_value_step(step)
        .child(chart(f, c, mode, value, bounds))
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, w, cx| {
            if !down.current(v) { return; }
            let (Some(b), Some(f)) = (measured.get(), active(v)) else { return; };
            f.mixer.focus.focus(w, cx);
            f.mixer.draft = Some((b, down.read(b, e.position)));
            cx.stop_propagation();
            cx.notify();
        }))
        .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
            if !e.dragging() || !moving.current(v) { return; }
            let Some((b, draft)) = active(v).and_then(|f| f.mixer.draft.as_mut()) else { return; };
            *draft = moving.read(*b, e.position);
            cx.notify();
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(release.clone()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(release))
        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
            if !target.current(v) { return; }
            let k = &e.keystroke;
            if k.modifiers.control || k.modifiers.platform || k.modifiers.alt || e.is_held { return; }
            let Some(f) = active(v) else { return; };
            if k.key.as_str() == "escape" {
                if f.mixer.draft.take().is_none() { f.mixer.mode = None; }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if f.mixer.draft.is_some() { return; }
            let amount = if k.modifiers.shift { 10. } else { 1. };
            let Some(next) = mode.keyboard_value(k.key.as_str(), value, amount, frame, target.duration) else { return; };
            cx.stop_propagation();
            target.save(v, next, cx);
        }));
    for (action, direction) in [(AccessibleAction::Increment, 1.), (AccessibleAction::Decrement, -1.), (AccessibleAction::SetValue, 0.)] {
        let view = cx.weak_entity();
        let target = accessible.clone();
        graph = graph.on_a11y_action(action, move |data, window, cx| {
            if !window.is_visible() || !window.is_window_active() { return; }
            let _ = view.update(cx, |v, cx| {
                if !target.current(v) || active(v).is_none_or(|f| f.mixer.draft.is_some()) { return; }
                let raw = if direction == 0. {
                    let Some(gpui_kit::accesskit::ActionData::NumericValue(n)) = data else { return };
                    if !(low..=high).contains(n) { return; }
                    *n
                } else {
                    (target.value * scale + direction * step).clamp(low, high)
                };
                let next = match mode {
                    Knob::Level => raw.round() / 100.,
                    Knob::Speed => (raw * 100.).round() / 100.,
                    _ => (raw * tb as f64).round().clamp(0., target.duration),
                };
                target.save(v, next, cx);
            });
        });
    }
    panel = panel.child(label).child(graph)
        .child("Drag or use the arrow keys. Hold Shift for larger steps. Escape cancels a drag.");
    if matches!(mode, Knob::FadeIn | Knob::FadeOut) {
        let mut presets = div().flex().flex_wrap().gap_2();
        for (name, fade) in [("Clear both fades", 0), ("Fade both ends by 0.5 s", (tb as f64 * 0.5).round() as u32)] {
            let target = Target { id: c.id.clone(), index: t.index.clone(), mode, value, duration: f64::from(c.duration) };
            let same = (fade, fade) == (c.fade_in, c.fade_out);
            presets = presets.child(Button::new(SharedString::from(format!("work.video.mixer.{name}"))).label(name)
                .on_activate(same || fade > c.duration / 2, cx.listener(move |v, _, _, cx| {
                    if !target.current(v) { return; }
                    apply_rail_edit(v, &target.id, Some(Edit::Inspector(Setting::Fades { fade_in: fade, fade_out: fade })), cx);
                })));
        }
        panel = panel.child(presets);
    }
    panel
}

#[cfg(test)]
mod keyboard_value_tests {
    use super::Knob;

    #[::core::prelude::v1::test]
    fn fade_out_keyboard_matches_accessible_value_without_changing_pointer_direction() {
        let knob = Knob::FadeOut;
        assert_eq!(knob.keyboard_value("left", 50., 1., 5., 100.), Some(45.));
        assert_eq!(knob.keyboard_value("right", 50., 1., 5., 100.), Some(55.));
        assert_eq!(knob.keyboard_value("home", 50., 1., 5., 100.), Some(0.));
        assert_eq!(knob.keyboard_value("end", 50., 1., 5., 100.), Some(100.));
        assert_eq!(knob.read(0., 100.), 100.);
        assert_eq!(knob.read(1., 100.), 0.);
    }
}
