//! Choose overlapping clips from the full saved index, including peers that
//! are off the selected inspector page. Each paired edit is one history entry.
use super::*;
use musebench_core::work::creative_edit::controls::timeline::FadeMode;

#[derive(Clone)]
struct Selection {
    index: Arc<ClipIndex>,
    clip: String,
    choice: Option<usize>,
}

impl Selection {
    fn new(f: &Form, t: &Timeline, clip: &Clip) -> Self {
        Self { index: t.index.clone(), clip: clip.id.clone(), choice: f.mixer.overlap }
    }

    fn current(&self, v: &OrdinaryStartupView) -> bool {
        !v.work.busy && !v.work.fenced && !v.work.has_unsaved()
            && v.work.selected.as_ref().and_then(|(_, _, d)| d.controls.timeline.as_ref())
                .is_some_and(|t| Arc::ptr_eq(&t.index, &self.index))
            && v.work.objects.as_ref().and_then(|p| p.timeline.as_ref())
                .is_some_and(|f| f.clip.as_ref() == Some(&self.clip) && f.mixer.overlap == self.choice)
    }
}

pub(super) fn toggle(
    row: Div, f: &Form, t: &Timeline, c: &Clip, busy: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let selection = Selection::new(f, t, c);
    row.child(Button::new("work.video.audio.overlaps")
        .label(if selection.choice.is_some() { "Close audio crossfade" } else { "Audio crossfade" })
        .on_activate(busy, cx.listener(move |v, _, _, cx| {
            if !selection.current(v) { return; }
            let Some(f) = active(v) else { return; };
            f.mixer.reset();
            f.mixer.mode = None;
            f.mixer.overlap = selection.choice.is_none().then_some(0);
            cx.notify();
        })))
}

pub(super) fn controls(
    f: &Form, t: &Timeline, c: &Clip, choice: usize, tb: u64, busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let panel = div().flex().flex_col().gap_2();
    let Some((_, choices)) = f.mixer.choices.as_ref().filter(|(index, _)| Arc::ptr_eq(index, &t.index))
        else { return panel; };
    let n = choice.min(choices.len().saturating_sub(1));
    let Some(&(a, b)) = choices.get(n) else {
        return panel.child("Overlap the end of one audio or video clip with the beginning of another. Both clips need time outside the overlap.");
    };
    let Some(pair) = t.audio_pair(a, b) else { return panel; };
    let from = &t.index.entries()[a];
    let into = &t.index.entries()[b];
    let (outgoing, incoming) = pair.current_fades();
    let timing = format!("Overlap {} of {} · {}–{} s · {} s",
        n + 1, choices.len(), seconds(pair.start(), tb), seconds(pair.end(), tb), seconds(pair.duration(), tb));
    let mut panel = panel.child(timing)
        .child(format!("Fade out · {} · currently {} s", from.label, seconds(outgoing, tb)))
        .child(format!("Fade in · {} · currently {} s", into.label, seconds(incoming, tb)));
    let mut row = div().flex().flex_wrap().gap_2();
    if choices.len() > 1 {
        for (label, next, disabled) in [
            ("Previous overlap", n.saturating_sub(1), n == 0),
            ("Next overlap", n + 1, n + 1 == choices.len()),
        ] {
            let selection = Selection::new(f, t, c);
            row = row.child(Button::new(SharedString::from(format!("work.video.overlap.{label}")))
                .label(label).on_activate(busy || disabled, cx.listener(move |v, _, _, cx| {
                    if !selection.current(v) { return; }
                    if let Some(f) = active(v) {
                        f.mixer.overlap = Some(next);
                        cx.notify();
                    }
                })));
        }
    }
    let selection = Selection::new(f, t, c);
    let (start, end) = (pair.start(), pair.end());
    let playable = pair.duration() > 1 && u64::from(pair.duration()) <= tb.saturating_mul(7200);
    row = row.child(Button::new("work.video.overlap.listen").label("Play saved overlap")
        .on_activate(busy || !playable, cx.listener(move |v, _, w, cx| {
            if !selection.current(v) { return; }
            range::seek_tick(v, &selection.index, start, w, cx);
            v.play_video_interval(u64::from(start), u64::from(end), w, cx);
        })));
    if pair.locked() {
        return panel.child(row).child("Unlock both tracks and any linked tracks to change this overlap.");
    }
    for (mode, label) in [
        (FadeMode::Audio, "Crossfade audio"),
        (FadeMode::AudioAndPicture, "Crossfade audio and picture"),
        (FadeMode::RemoveAudio, "Clear matching audio fades"),
        (FadeMode::RemoveBoth, "Clear matching audio and picture fades"),
    ] {
        if !pair.enabled(mode) { continue; }
        let selection = Selection::new(f, t, c);
        let pair = pair.clone();
        row = row.child(Button::new(SharedString::from(format!("work.video.overlap.{mode:?}")))
            .label(label).on_activate(busy, cx.listener(move |v, _, _, cx| {
                if !selection.current(v) { return; }
                let change = Change::AudioCrossfade { pair: pair.clone(), mode };
                v.work.apply_direct(v.saved.inputs.work_package(),
                    DirectEdit::Manage(Action::Timeline(change)), "Overlapping fades saved", cx);
            })));
    }
    panel = panel.child(row)
        .child("The outgoing and incoming fades use the full overlap. Other fades, clip timing, gain and ducking stay in place.");
    if pair.can_blend_picture() {
        panel = panel.child("The picture option also sets the incoming video’s transition to the overlap length.");
    }
    if pair.quiet() {
        panel = panel.child("A clip or track is muted or at zero gain. Changing fades leaves that setting in place.");
    }
    panel
}
