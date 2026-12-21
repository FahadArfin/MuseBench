use super::*;
use gpui_kit::component::input::{Input, InputState};
use musebench_core::work::video_export::{Quality, VideoOptions};
pub(super) struct Timeline {
    timebase: u64,
    end: u64,
    start_input: Entity<InputState>,
    end_input: Entity<InputState>,
    _range_changes: Vec<Subscription>,
    trim: bool,
    quality: Quality,
    omit: bool,
}
impl Timeline {
    pub(super) fn open(
        timebase: u64,
        end: u64,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Self {
        let mut input = |value: String| {
            let q = cx.new(|cx| InputState::new(window, cx).validate(|s, _| s.len() <= 32));
            q.update(cx, |i, cx| i.set_value(value, window, cx));
            q
        };
        let start_input = input("0".into());
        let end_input = input((end as f64 / timebase.max(1) as f64).to_string());
        let changes = [&start_input, &end_input].into_iter().map(|field| {
            cx.subscribe_in(field, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
        }).collect();
        Self {
            timebase,
            end,
            start_input,
            end_input,
            _range_changes: changes,
            trim: false,
            quality: Quality::Balanced,
            omit: false,
        }
    }
    pub(super) fn read(
        &self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<VideoOptions, &'static str> {
        if self.trim {
            for f in [&self.start_input, &self.end_input] {
                if f.update(cx, |i, cx| i.marked_text_range(window, cx).is_some()) {
                    return Err("Finish entering the video range before exporting");
                }
            }
        }
        self.settings(cx)
    }
    pub(super) fn review(
        &self,
        cx: &Context<OrdinaryStartupView>,
    ) -> (Option<(u64, u64)>, Quality) {
        let clock = self.settings(cx).ok().map(|o| {
            (self.timebase, o.end_tick.unwrap_or(self.end) - o.start_tick.unwrap_or(0))
        });
        (clock, self.quality)
    }
    fn settings(&self, cx: &Context<OrdinaryStartupView>) -> Result<VideoOptions, &'static str> {
        let mut o = VideoOptions {
            quality: self.quality,
            omit_captions: self.omit,
            ..Default::default()
        };
        if self.trim {
            let mut ticks = Vec::new();
            for f in [&self.start_input, &self.end_input] {
                let sec = f
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite() && *n >= 0.)
                    .ok_or("Choose nonnegative range times in seconds")?;
                if sec > self.end as f64 / self.timebase.max(1) as f64 {
                    return Err("The video export range must stay within the saved timeline");
                }
                ticks.push((sec * self.timebase as f64).round() as u64);
            }
            if ticks[0] >= ticks[1] || ticks[1] > self.end {
                return Err("Choose a nonempty range within the saved timeline");
            }
            o.start_tick = Some(ticks[0]);
            o.end_tick = Some(ticks[1]);
        }
        Ok(o)
    }
    pub(super) fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut quality = div().flex().flex_wrap().gap_2().child("Video quality");
        for (i, (label, q)) in [
            ("Draft", Quality::Draft),
            ("Balanced", Quality::Balanced),
            ("High", Quality::High),
        ]
        .into_iter()
        .enumerate()
        {
            quality = quality.child(
                Button::new(("work.video.export.quality", i))
                    .label(label)
                    .on_activate(
                        busy || q == self.quality,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(t) = this
                                .work
                                .motion_export
                                .as_mut()
                                .and_then(|f| f.timeline.as_mut())
                            {
                                t.quality = q;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(quality)
            .child(
                Button::new("work.video.export.captions")
                    .label(if self.omit {
                        "Include captions"
                    } else {
                        "Export without captions"
                    })
                    .on_activate(
                        busy,
                        cx.listener(|this, _, _, cx| {
                            if let Some(t) = this
                                .work
                                .motion_export
                                .as_mut()
                                .and_then(|f| f.timeline.as_mut())
                            {
                                t.omit = !t.omit;
                                cx.notify();
                            }
                        }),
                    ),
            )
            .child(
                Button::new("work.video.export.range")
                    .label(if self.trim {
                        "Use full timeline"
                    } else {
                        "Choose a time range"
                    })
                    .on_activate(
                        busy,
                        cx.listener(|this, _, _, cx| {
                            if let Some(t) = this
                                .work
                                .motion_export
                                .as_mut()
                                .and_then(|f| f.timeline.as_mut())
                            {
                                t.trim = !t.trim;
                                cx.notify();
                            }
                        }),
                    ),
            );
        if self.trim {
            for (label, f) in [
                ("Video start (seconds)", &self.start_input),
                ("Video end (seconds)", &self.end_input),
            ] {
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .child(label)
                        .child(Input::new(f).aria_label(label).disabled(busy)),
                );
            }
        }
        panel
    }
}
