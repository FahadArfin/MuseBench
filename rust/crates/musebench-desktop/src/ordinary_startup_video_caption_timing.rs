//! Independently editable cue boundaries and direct actions for overlapping cues.
use super::*;
use musebench_core::work::creative_edit::controls::Cue;

#[derive(IntoElement)]
struct Boundary {
    key: SharedString,
    id: String,
    start: bool,
    saved: u32,
    timebase: u64,
    session: WeakEntity<InputState>,
    owner: WeakEntity<OrdinaryStartupView>,
    index: Arc<ClipIndex>,
    busy: bool,
}

pub(super) fn boundaries(
    mut body: Div, cue: &Cue, tb: u64, panel: &Panel, index: &Arc<ClipIndex>,
    busy: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    // Saving one boundary only resets its own input. A pending change to the
    // other edge survives the confirmed revision if its saved value is unchanged.
    for (start, saved) in [(true, cue.start), (false, cue.end)] {
        let key = format!("work.caption.edge.{}.{start}.{tb}.{saved}.{}", panel.seconds.entity_id(), cue.id);
        body = body.child(Boundary {
            key: key.into(), id: cue.id.clone(), start, saved, timebase: tb,
            session: panel.seconds.downgrade(), owner: cx.weak_entity(), index: index.clone(), busy,
        });
    }
    body
}

fn ticks(input: &Entity<InputState>, tb: u64, cx: &App) -> Option<u32> {
    let seconds = input.read(cx).value().parse::<f64>().ok()?;
    let tick = (seconds * tb as f64).round();
    (0.0..=f64::from(i32::MAX)).contains(&tick).then_some(tick as u32)
}

impl RenderOnce for Boundary {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tb = self.timebase;
        let edge = if self.start { "start" } else { "end" };
        let initial = seconds(self.saved, tb);
        let state = window.use_keyed_state(self.key, cx, |window, cx| {
            cx.new(|cx| InputState::new(window, cx).default_value(initial.clone()).validate(|s, _| {
                s.len() <= 20 && s.matches('.').count() <= 1
                    && s.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            }))
        });
        let input = state.read(cx).clone();
        let mut row = div().flex().flex_wrap().items_center().gap_2()
            .child(if self.start { "Start (s)" } else { "End (s)" })
            .child(div().w(px(128.)).child(Input::new(&input)
                .aria_label(format!("Caption {edge} (seconds)")).disabled(self.busy)));
        // Use an exact project tick when a millisecond is not representable.
        let (step, unit) = if tb % 1000 == 0 { ((tb / 1000) as u32, "ms") } else { (1, "tick") };
        for (key, sign, later) in [("less", "−", false), ("more", "+", true)] {
            let input = input.clone();
            let direction = if later { "later" } else { "earlier" };
            row = row.child(Button::new(SharedString::from(format!("work.caption.{edge}.{key}")))
                .label(format!("{sign}1 {unit}"))
                .accessibility_label(format!("Move caption {edge} 1 {unit} {direction}"))
                .on_activate(self.busy, move |_, w, cx| {
                    if input.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) { return; }
                    let Some(at) = ticks(&input, tb, cx) else { return; };
                    let next = if later { at.saturating_add(step).min(i32::MAX as u32) }
                        else { at.saturating_sub(step) };
                    input.update(cx, |i, cx| i.set_value(seconds(next, tb), w, cx));
                }));
        }
        let reset = input.clone();
        row.child(Button::new(SharedString::from(format!("work.caption.{edge}.reset")))
            .label("Reset").accessibility_label(format!("Reset caption {edge} time"))
            .on_activate(self.busy, move |_, w, cx| {
                if reset.update(cx, |i, cx| i.marked_text_range(w, cx).is_none()) {
                    reset.update(cx, |i, cx| i.set_value(initial.clone(), w, cx));
                }
            }))
            .child(Button::new(SharedString::from(format!("work.caption.{edge}.save")))
                .label(format!("Save caption {edge}"))
                .on_activate(self.busy, move |_, w, cx| {
                    if input.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) { return; }
                    let value = ticks(&input, tb, cx);
                    let _ = self.owner.update(cx, |v, cx| {
                        if !current(&v.work, &self.index) || !v.work.objects.as_ref()
                            .is_some_and(|p| p.seconds.entity_id() == self.session.entity_id()
                                && p.cues.len() == 1 && p.cues[0] == self.id) { return; }
                        let Some((_, _, doc)) = &v.work.selected else { return; };
                        let Some(tick) = value else {
                            v.work.notice = Some(format!("Enter a caption {edge} between 0 and {} seconds.",
                                seconds(i32::MAX as u32, tb)));
                            cx.notify();
                            return;
                        };
                        let action = if self.start { Action::Start { id: self.id.clone(), tick } }
                            else { Action::End { id: self.id.clone(), tick } };
                        if !action.permitted(&doc.controls) {
                            v.work.notice = Some(if tick == self.saved {
                                format!("The caption {edge} is already at {} seconds.", seconds(tick, tb))
                            } else { "The caption must end after it starts.".into() });
                            cx.notify();
                            return;
                        }
                        v.work.apply_direct(v.saved.inputs.work_package(), DirectEdit::Manage(action),
                            "Caption timing saved", cx);
                    });
                }))
    }
}

pub(super) fn active_cues(
    mut body: Div, doc: &WorkDocumentRead, panel: &Panel, tick: u32, busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let Some(t) = &doc.controls.timeline else { return body; };
    let active = doc.controls.cues.iter().enumerate()
        .filter(|(_, c)| c.start <= tick && tick < c.end).collect::<Vec<_>>();
    if active.is_empty() || active.len() == 1 && panel.cues.len() == 1 && panel.cues[0] == active[0].1.id {
        return body;
    }
    if active.len() > 1 {
        let ids = active.iter().map(|(_, cue)| cue.id.clone()).collect::<Vec<_>>();
        let index = t.index.clone();
        body = body.child(Button::new("work.caption.select.active")
            .label(format!("Select only the {} active captions on this page", ids.len()))
            .on_activate(busy || panel.cues == ids, cx.listener(move |v, _, _, cx| {
                if !current(&v.work, &index) { return; }
                let Some(at) = v.work.preview_tick() else { return; };
                let Some((_, _, doc)) = &v.work.selected else { return; };
                let visible = doc.controls.cues.iter().filter(|c| c.start <= at && at < c.end);
                if !visible.map(|c| &c.id).eq(ids.iter()) { return; }
                if let Some(p) = &mut v.work.objects { p.cues.clone_from(&ids); }
                cx.notify();
            })));
    }
    for (pos, cue) in active {
        let id = cue.id.clone();
        let index = t.index.clone();
        let tb = doc.controls.timebase;
        let summary = format!("{} on this page · {} to {} s · {}", pos + 1, seconds(cue.start, tb),
            seconds(cue.end, tb), cue.text);
        let split = Action::Split { id: id.clone(), tick };
        body = body.child(div().flex().flex_wrap().items_center().gap_2()
            .child(Button::new(("work.caption.active.split", pos)).label("Split at playhead")
                .accessibility_label(format!("Split active caption {summary} at playhead"))
                .on_activate(busy || !t.captions.can_add() || !split.permitted(&doc.controls),
                    cx.listener(move |v, _, _, cx| {
                        if !current(&v.work, &index) { return; }
                        let Some(tick) = v.work.preview_tick() else { return; };
                        let Some((_, _, doc)) = &v.work.selected else { return; };
                        if !doc.controls.cues.iter().any(|c| c.id == id && c.start <= tick && tick < c.end) {
                            return;
                        }
                        v.work.apply_direct(v.saved.inputs.work_package(),
                            DirectEdit::Manage(Action::Split { id: id.clone(), tick }), "Caption split", cx);
                    }))).child(summary));
    }
    body
}
