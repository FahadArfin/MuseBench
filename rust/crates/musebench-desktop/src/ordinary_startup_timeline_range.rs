//! Timeline transport and selected-clip marks. Only a focused transport
//! responds to editing shortcuts, so typing in a label never cuts footage.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum TrimEdge {
    Start,
    End,
}

impl TrimEdge {
    fn key(key: &str, shift: bool) -> Option<Self> {
        if shift { return None; }
        match key {
            "q" | "Q" => Some(Self::Start),
            "w" | "W" => Some(Self::End),
            _ => None,
        }
    }

    // Both inspector and keyboard submit source ticks to the same checked
    // timeline operation. The core owns frame rounding and linked edits.
    pub(super) fn edit(self, start: u32, duration: u32, at: u32, ripple: bool) -> Option<Edit> {
        let end = start.checked_add(duration)?;
        if at <= start || at >= end { return None; }
        Some(match self {
            Self::Start => Edit::Trim { start: at, end, ripple },
            Self::End => Edit::Trim { start, end: at, ripple },
        })
    }
}

#[derive(Clone, Copy)]
enum Control {
    Trim(TrimEdge),
    Frame(bool),
    Cut(bool),
    Play,
    PlayMarks,
    Seek(u32),
    Mark(usize),
    Clear,
    Split,
    SplitAll,
    Delete,
    Keep,
    Remove,
    Retime,
    FadeEdges,
    CloseGap(bool),
}

pub(super) fn clock(f: &Form, tb: u64, end: u32, cx: &Context<OrdinaryStartupView>) -> Option<u32> {
    let seconds = f.seconds.read(cx).value().trim().parse::<f64>().ok()?;
    let tick = (seconds * tb as f64).round();
    (0. ..=f64::from(end)).contains(&tick).then_some(tick as u32)
}

pub(super) fn seek_tick(
    v: &mut OrdinaryStartupView, index: &Arc<musebench_core::work::creative_edit::controls::timeline::index::ClipIndex>,
    tick: u32, win: &mut Window, cx: &mut Context<OrdinaryStartupView>,
) {
    run(v, index, Control::Seek(tick), win, cx);
}

pub(super) fn step(
    v: &mut OrdinaryStartupView, index: &Arc<musebench_core::work::creative_edit::controls::timeline::index::ClipIndex>,
    forward: bool, win: &mut Window, cx: &mut Context<OrdinaryStartupView>,
) {
    run(v, index, Control::Frame(forward), win, cx);
}

pub(super) fn shortcut(
    v: &mut OrdinaryStartupView, index: &Arc<musebench_core::work::creative_edit::controls::timeline::index::ClipIndex>,
    e: &KeyDownEvent, win: &mut Window, cx: &mut Context<OrdinaryStartupView>,
) {
    let k = &e.keystroke;
    if k.modifiers.control || k.modifiers.platform || k.modifiers.alt { return; }
    let control = match k.key.as_str() {
        "left" if k.modifiers.shift => Control::Cut(false),
        "right" if k.modifiers.shift => Control::Cut(true),
        "left" => Control::Frame(false),
        "right" => Control::Frame(true),
        _ if e.is_held => return,
        "home" => Control::Seek(0),
        "end" => Control::Seek(u32::MAX),
        "space" => Control::Play,
        "i" => Control::Mark(0),
        "o" => Control::Mark(1),
        "s" | "S" if k.modifiers.shift => Control::SplitAll,
        "s" => Control::Split,
        "delete" | "backspace" => Control::Delete,
        "escape" => Control::Clear,
        key => {
            let Some(edge) = TrimEdge::key(key, k.modifiers.shift) else { return };
            if e.prefer_character_input || crate::ordinary_startup_view::native_composition() {
                return;
            }
            win.prevent_default();
            Control::Trim(edge)
        }
    };
    cx.stop_propagation();
    run(v, index, control, win, cx);
}

fn change(
    control: Control, f: &Form, t: &Timeline, tb: u64, at: Option<u32>,
) -> Option<Change> {
    if matches!(control, Control::SplitAll) {
        return t.split_all(at?, tb);
    }
    let c = t.clip(f.clip.as_deref()?)?;
    let edit = match control {
        Control::Trim(edge) => edge.edit(c.start, c.duration, at?, f.ripple)?,
        Control::Split => Edit::Split(at?),
        Control::Delete => Edit::Delete { ripple: f.ripple },
        Control::Keep => Edit::Trim { start: f.marks[0]?, end: f.marks[1]?, ripple: f.ripple },
        Control::Remove => Edit::RemoveRange { start: f.marks[0]?, end: f.marks[1]?, ripple: f.ripple },
        Control::Retime => t.speed_for_duration(
            &c.id, f.marks[1]?.checked_sub(f.marks[0]?)?, tb, f.ripple,
        )?,
        Control::FadeEdges => {
            let (start, end) = (f.marks[0]?, f.marks[1]?);
            if start >= end { return None; }
            Edit::Inspector(Setting::Fades {
                fade_in: start.checked_sub(c.start)?,
                fade_out: c.start.checked_add(c.duration)?.checked_sub(end)?,
            })
        }
        Control::CloseGap(before) => Edit::Move {
            at: t.close_gap(&c.id, before, tb)?, track: c.track.clone(),
        },
        _ => return None,
    };
    let op = Change::Clip { id: c.id.clone(), edit };
    op.permitted(t, tb).then_some(op)
}

fn playback_bounds(f: &Form, t: &Timeline, tb: u64) -> Option<(u32, u32)> {
    let c = t.clip(f.clip.as_deref()?)?;
    let (start, end) = (f.marks[0]?, f.marks[1]?);
    let length = end.checked_sub(start)?;
    (start >= c.start && end <= c.start.checked_add(c.duration)? && length > 1
        && u64::from(length) <= tb.saturating_mul(7200)).then_some((start, end))
}

fn run(
    v: &mut OrdinaryStartupView, index: &Arc<musebench_core::work::creative_edit::controls::timeline::index::ClipIndex>,
    control: Control, win: &mut Window, cx: &mut Context<OrdinaryStartupView>,
) {
    if v.work.busy || v.work.fenced || v.work.has_unsaved() { return; }
    let Some((_, _, doc)) = &v.work.selected else { return; };
    let Some(t) = doc.controls.timeline.as_ref().filter(|t| Arc::ptr_eq(&t.index, index)) else { return; };
    let Some(f) = v.work.objects.as_ref().and_then(|p| p.timeline.as_ref()) else { return; };
    if f.seconds.update(cx, |i, cx| i.marked_text_range(win, cx).is_some()) { return; }
    let tb = doc.controls.timebase;
    let at = clock(f, tb, t.end, cx);
    let mut play_until = None;
    let target = match control {
        Control::Frame(forward) => at.and_then(|a| t.adjacent_frame(a, tb, forward)),
        Control::Cut(forward) => at.and_then(|a| t.adjacent_cut(a, forward)),
        Control::Seek(tick) => Some(tick.min(t.end)),
        Control::Play => {
            v.toggle_video_transport(win, cx);
            return;
        }
        Control::PlayMarks => {
            let Some((start, end)) = playback_bounds(f, t, tb) else { return; };
            play_until = Some(end);
            Some(start)
        }
        Control::Clear => {
            if let Some(f) = active(v) { f.marks = [None, None]; }
            cx.notify();
            return;
        }
        Control::Mark(slot) => {
            let Some(c) = f.clip.as_deref().and_then(|id| t.clip(id)) else { return; };
            let end = c.start.saturating_add(c.duration);
            let mark = at.map(|tick| if tick == c.start || tick == end { tick } else { t.frame_at(tick, tb) });
            let Some(mark) = mark.filter(|tick| *tick >= c.start && *tick <= end
                && (slot == 0 && *tick < end || slot == 1 && *tick > c.start))
            else {
                v.work.notice = Some("Choose a time inside the selected clip for this mark.".into());
                cx.notify();
                return;
            };
            if let Some(f) = active(v) {
                f.marks[slot] = Some(mark);
                if let [Some(a), Some(b)] = f.marks {
                    if b <= a { f.marks[1 - slot] = None; }
                }
            }
            cx.notify();
            return;
        }
        _ => {
            if let Some(op) = change(control, f, t, tb, at) {
                let label = match control {
                    Control::SplitAll => "Timeline split saved",
                    Control::Trim(TrimEdge::Start) => "Clip start trimmed to playhead",
                    Control::Trim(TrimEdge::End) => "Clip end trimmed to playhead",
                    _ => "Timeline change saved",
                };
                v.work.apply_direct(v.saved.inputs.work_package(),
                    DirectEdit::Manage(Action::Timeline(op)), label, cx);
            } else if matches!(control, Control::SplitAll) {
                v.work.notice = Some(split_status(t, at, tb).0);
                cx.notify();
            } else if matches!(control, Control::Trim(_)) {
                v.work.notice = Some("Select a clip, unlock its linked tracks and place the playhead at a frame inside the clip.".into());
                cx.notify();
            } else {
                v.work.notice = Some("Choose a valid range and unlock each linked track before editing.".into());
                cx.notify();
            }
            return;
        }
    };
    if let Some(target) = target {
        let end = t.end;
        if let Some(f) = active(v) {
            f.set_playhead(target, end, tb, win, cx);
            let x = target as f32 / tb as f32 * f.zoom;
            let width = (f32::from(f.rail.bounds().size.width) - 170.).max(100.);
            let old = f.rail.offset();
            let screen = x + f32::from(old.x);
            if screen < 0. || screen > width {
                f.rail.set_offset(point(px(-(x - width / 3.).max(0.)), old.y));
            }
        }
        v.work.seek_video_frame(v.saved.inputs.work_package(), target, win, cx);
        if let Some(until) = play_until {
            v.play_video_interval(u64::from(target), u64::from(until), win, cx);
        }
        cx.notify();
    }
}

pub(super) fn waveform_actions(
    f: &Form, t: &Timeline, tb: u64, busy: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut row = div().flex().flex_wrap().gap_2();
    let at = clock(f, tb, t.end, cx);
    for (key, label, action) in [
        ("listen", "Play marked timeline", Control::PlayMarks),
        ("split", "Split at playhead", Control::Split),
        ("keep", "Keep selection", Control::Keep),
        ("remove", "Remove selection", Control::Remove),
        ("fade", "Fade outside selection", Control::FadeEdges),
        ("clear", "Clear marks", Control::Clear),
    ] {
        let allowed = match action {
            Control::PlayMarks => playback_bounds(f, t, tb).is_some(),
            Control::Clear => f.marks != [None, None],
            _ => change(action, f, t, tb, at).is_some(),
        };
        let (index, clip, marks, ripple) = (t.index.clone(), f.clip.clone(), f.marks, f.ripple);
        row = row.child(Button::new(SharedString::from(format!("work.clip.waveform.{key}")))
            .label(label).on_activate(busy || !allowed, cx.listener(move |v, _, w, cx| {
                let Some(form) = v.work.objects.as_ref().and_then(|p| p.timeline.as_ref()) else { return; };
                if form.clip == clip && form.marks == marks && form.ripple == ripple && form.waveform_drag.is_none() {
                    run(v, &index, action, w, cx);
                }
            })));
    }
    row
}

fn split_status(t: &Timeline, at: Option<u32>, tb: u64) -> (String, bool) {
    let Some(tick) = at else {
        return ("Enter a playhead time within the timeline to split across tracks.".into(), false);
    };
    let plan = t.split_summary(tick, tb);
    let time = seconds(plan.frame, tb);
    if plan.exceeds_limit {
        return ("This split would exceed the project limit of 10,000 clips.".into(), false);
    }
    if plan.exceeds_link_limit {
        return ("A linked clip would exceed the project’s identifier limit. Lock its track to exclude the group.".into(), false);
    }
    if !plan.available() {
        let reason = if plan.skipped > 0 {
            "Unlock each linked track and choose a frame inside every linked clip."
        } else {
            "Choose a frame between a clip’s start and end."
        };
        return (format!("No clips to split at {time} s. {reason}"), false);
    }
    let clips = if plan.clips == 1 { "clip" } else { "clips" };
    let tracks = if plan.tracks == 1 { "track" } else { "tracks" };
    let mut label = format!("{} {clips} on {} {tracks} at {time} s. One undo reverses all these cuts.",
        plan.clips, plan.tracks);
    if plan.skipped > 0 {
        label.push_str(&format!(" Skipping {} due to track locks or linked clip boundaries.", plan.skipped));
    }
    (label, true)
}

pub(super) fn controls(
    f: &Form, t: &Timeline, tb: u64, preview: Option<u32>, busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let at = clock(f, tb, t.end, cx);
    let index = t.index.clone();
    let status = if let Some(drag) = &f.scrub {
        format!("Seek to {} s · Release to view the frame, Escape to cancel", seconds(drag.tick, tb))
    } else {
        let mut text = format!("Playhead {} s of {} s", at.map(|t| seconds(t, tb)).unwrap_or_else(|| "—".into()), seconds(t.end, tb));
        if let Some(tick) = preview.filter(|tick| Some(*tick) != at) {
            text.push_str(&format!(" · Displayed frame {} s", seconds(tick, tb)));
        }
        text
    };
    let shortcuts = div().id("work.video.transport").role(Role::Group)
        .aria_label(format!("{status}. Video editing shortcuts"))
        .focusable().tab_stop(true).child(status)
        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, win, cx| {
            if !busy { shortcut(v, &index, e, win, cx); }
        }));
    let tool = |label: &'static str, command: Control, disabled: bool, cx: &mut Context<OrdinaryStartupView>| {
        let index = t.index.clone();
        Button::new(SharedString::from(format!("work.video.transport.{label}"))).label(label)
            .on_activate(busy || disabled, cx.listener(move |v, _, win, cx| run(v, &index, command, win, cx)))
    };
    let mut transport = div().flex().flex_wrap().gap_2()
        .child(tool("Go to start", Control::Seek(0), t.end == 0, cx))
        .child(tool("Preview timeline time", Control::Seek(at.unwrap_or(0)), t.end == 0 || at.is_none(), cx))
        .child(tool("Use displayed frame time", Control::Seek(preview.unwrap_or(0)), preview.is_none(), cx));
    for (name, forward, cut) in [
        ("Previous cut", false, true), ("Previous frame", false, false),
        ("Next frame", true, false), ("Next cut", true, true),
    ] {
        let target = at.and_then(|tick| if cut { t.adjacent_cut(tick, forward) }
            else { t.adjacent_frame(tick, tb, forward) });
        transport = transport.child(tool(name, if cut { Control::Cut(forward) }
            else { Control::Frame(forward) }, target.is_none(), cx));
    }
    let (summary, can_split_all) = split_status(t, at, tb);
    let split = div().flex().flex_wrap().gap_2()
        .child(tool("Split across tracks", Control::SplitAll, !can_split_all, cx))
        .child(div().id("work.video.split-all.summary").role(Role::Status)
            .aria_label(summary.clone()).child(summary));
    let mut panel = div().flex().flex_col().gap_2()
        .when(t.end > 0, |p| p.child(scrub::slider(f, t, tb, at, busy, cx)))
        .child(shortcuts)
        .child(transport)
        .child(split)
        .child("Focus the playhead or seek bar. Arrows step frames, Shift jumps between cuts and Space toggles the open preview. I and O set marks, S splits the selection, Shift+S splits across tracks and Delete removes the selection.")
        .child("Q trims the selected clip’s start to the playhead. W trims its end. Both use the current ripple setting and affect linked clips.");
    let Some(c) = f.clip.as_deref().and_then(|id| t.clip(id)) else { return panel; };
    let locked = !t.group_editable(&c.id);
    let mut marks = div().flex().flex_wrap().gap_2()
        .child(tool("Go to clip start", Control::Seek(c.start), false, cx))
        .child(tool("Go to clip end", Control::Seek(c.start.saturating_add(c.duration)), false, cx))
        .child(tool("Mark in", Control::Mark(0), at.is_none(), cx))
        .child(tool("Mark out", Control::Mark(1), at.is_none(), cx))
        .child(tool("Play marked timeline", Control::PlayMarks, playback_bounds(f, t, tb).is_none(), cx))
        .child(tool("Clear marks", Control::Clear, f.marks == [None, None], cx));
    for (slot, label) in ["Go to in mark", "Go to out mark"].into_iter().enumerate() {
        if let Some(tick) = f.marks[slot] {
            marks = marks.child(tool(label, Control::Seek(tick), false, cx));
        }
    }
    let mut edit = div().flex().flex_wrap().gap_2();
    for (label, command) in [
        ("Keep marked range", Control::Keep),
        ("Remove marked range", Control::Remove),
        ("Close gap before clip", Control::CloseGap(true)),
        ("Close gap after clip", Control::CloseGap(false)),
    ] {
        edit = edit.child(tool(label, command, locked || change(command, f, t, tb, at).is_none(), cx));
    }
    if matches!(c.kind.as_str(), "video" | "audio") {
        for (label, command) in [
            ("Match speed to marked length", Control::Retime),
            ("Fade audio outside marks", Control::FadeEdges),
        ] {
            edit = edit.child(tool(label, command, locked || change(command, f, t, tb, at).is_none(), cx));
        }
        if let Some(Change::Clip { edit: Edit::Speed { speed, .. }, .. }) = change(Control::Retime, f, t, tb, at) {
            edit = edit.child(format!("Matching length keeps the clip start and plays the full source interval at {speed:.3}×."));
        }
    }
    let summary = |m: Option<u32>| m.map(|t| format!("{} s", seconds(t, tb))).unwrap_or_else(|| "unset".into());
    let status = format!("In {} · Out {} · Ripple {}", summary(f.marks[0]), summary(f.marks[1]),
        if f.ripple { "on" } else { "off" });
    panel = panel.child(marks).child(div().id("work.video.marks").role(Role::Status)
        .aria_label(status.clone()).child(status)).child(edit);
    if locked {
        panel = panel.child("Unlock the selected clip and any linked tracks to edit.");
    } else {
        panel = panel.child(if f.ripple {
            "Removing a range also shifts later clips on the affected tracks. Linked clips are edited together."
        } else {
            "Removing a range leaves a gap. Linked clips are edited together."
        });
    }
    panel
}


#[cfg(test)]
mod trim_tests {
    use super::{Edit, TrimEdge};

    #[::core::prelude::v1::test]
    fn timeline_keyboard_trim_uses_selected_edge_and_current_ripple_setting() {
        let start = TrimEdge::key("q", false).unwrap();
        let end = TrimEdge::key("w", false).unwrap();
        for ripple in [false, true] {
            assert!(matches!(start.edit(10, 50, 35, ripple),
                Some(Edit::Trim { start: 35, end: 60, ripple: saved }) if saved == ripple));
            assert!(matches!(end.edit(10, 50, 35, ripple),
                Some(Edit::Trim { start: 10, end: 35, ripple: saved }) if saved == ripple));
        }
    }

    #[::core::prelude::v1::test]
    fn timeline_keyboard_trim_rejects_boundaries_and_unrelated_keys() {
        for edge in [TrimEdge::Start, TrimEdge::End] {
            for tick in [0, 10, 60, 61] {
                assert!(edge.edit(10, 50, tick, false).is_none());
            }
            assert!(edge.edit(u32::MAX - 2, 10, u32::MAX - 1, true).is_none());
        }
        assert!(TrimEdge::key("q", true).is_none());
        assert!(TrimEdge::key("w", true).is_none());
        assert!(TrimEdge::key("s", false).is_none());
    }
}
