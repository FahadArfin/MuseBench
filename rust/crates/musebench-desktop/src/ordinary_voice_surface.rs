// One animated audio strip for the mic and hands-free modes. Only RMS
// measurements cross the audio/UI boundary. The editor owns dictated text,
// while conversational captions are transient and can never enable Send.
use unicode_segmentation::UnicodeSegmentation as _;

#[derive(Default)]
struct VoiceReveal {
    visible: String,
}
impl VoiceReveal {
    fn advance(&mut self, text: &str, animate: bool) -> bool {
        if self.visible == text {
            return false;
        }
        if !animate || text.is_empty() {
            self.visible = text.into();
            return true;
        }
        // ASR can revise a previous word. Keep only the common graphemes,
        // then catch up in at most a few ticks when a large chunk arrives.
        let mut same = 0;
        let mut left = self.visible.graphemes(true);
        for g in text.graphemes(true) {
            if left.next() != Some(g) {
                break;
            }
            same += g.len();
        }
        self.visible.truncate(same);
        let tail = &text[same..];
        let count = tail.graphemes(true).count();
        let step = count.div_ceil(4).max(2);
        let end = tail
            .grapheme_indices(true)
            .nth(step)
            .map_or(tail.len(), |(i, _)| i);
        self.visible.push_str(&tail[..end]);
        true
    }
}

// Preserve short peaks on narrow composers. On wide ones interpolate between
// readings. Quiet speech benefits from a gentler curve than linear RMS.
fn voice_bar(samples: &[u8], i: usize, bars: usize) -> f32 {
    let value = if bars <= samples.len() {
        let group = &samples[i * samples.len() / bars..(i + 1) * samples.len() / bars];
        f32::from(group.iter().copied().max().unwrap_or(0))
    } else {
        let sample = i as f32 * (samples.len() - 1) as f32 / (bars - 1) as f32;
        let k = sample.floor() as usize;
        let a = f32::from(samples[k]);
        let b = f32::from(samples[(k + 1).min(samples.len() - 1)]);
        a + (b - a) * sample.fract()
    };
    (value / 100.).clamp(0., 1.).sqrt()
}

// Paint one strip rather than laying out more than a hundred individual
// controls every time the microphone reports a new frame.
fn voice_waveform(history: [[u8; 4]; 28], paused: bool, cx: &App) -> Div {
    let accent = cx.theme().primary;
    let quiet = cx.theme().muted_foreground;
    div().flex_1().min_w_0().h(px(40.)).overflow_hidden().child(
        canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let width = f32::from(bounds.size.width);
                let height = f32::from(bounds.size.height);
                if width < 5. || height < 4. {
                    return;
                }
                let samples = history.as_flattened();
                let bars = ((width / 5.).floor() as usize).clamp(1, 200);
                let stride = width / bars as f32;
                let thickness = (stride * 0.58).clamp(2., 4.);
                for i in 0..bars {
                    let x = (i as f32 + 0.5) / bars as f32;
                    let level = voice_bar(samples, i, bars);
                    let bar = thickness + level * (height - thickness - 1.).max(0.);
                    let ink = if paused {
                        quiet.opacity(0.48)
                    } else {
                        let mut color = accent;
                        color.h = (color.h + 0.105 * (1. - x) - 0.055 * x).rem_euclid(1.);
                        color.opacity((0.30 + x * 0.38 + level * 0.56).min(1.))
                    };
                    let origin = bounds.origin
                        + point(px(width * x - thickness / 2.), px((height - bar) / 2.));
                    w.paint_quad(
                        fill(Bounds::new(origin, size(px(thickness), px(bar))), ink)
                            .corner_radii(px(thickness / 2.)),
                    );
                }
            },
        )
        .size_full(),
    )
}

impl OrdinaryStartupView {
    fn voice_caption(&self, call: &CallPane, cx: &App) -> Div {
        let caption = call.reveal.visible.replace(['\r', '\n'], " ");
        div()
            .w_full()
            .h(px(52.))
            .px_2()
            .flex()
            .items_center()
            .gap_1()
            .overflow_hidden()
            .child(
                div()
                    .id("voice.caption")
                    .role(Role::Label)
                    .aria_label("Voice transcript")
                    .aria_value(caption.clone())
                    .min_w_0()
                    .max_w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_overflow(TextOverflow::TruncateStart("…".into()))
                    .text_size(px(16.))
                    .text_color(cx.theme().foreground)
                    .child(caption),
            )
            .when(!call.control.cancel.load(Order::Acquire) && !call.control.muted.load(Order::Acquire), |row| {
                row.child(
                    div()
                        .w(px(2.))
                        .h(px(17.))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(cx.theme().primary),
                )
            })
    }

    pub(in crate::ordinary_startup_view) fn voice_editor(
        &self,
        input: &Entity<TextareaState>,
        editor: Div,
        cx: &App,
    ) -> Div {
        if let Some(call) = self
            .composer
            .voice
            .call
            .as_ref()
            .filter(|p| p.running && p.input == *input)
        {
            return self.voice_caption(call, cx);
        }
        // Keep the actual editor focused and its selection intact. Hide the
        // empty-field hint only until the first partial arrives.
        let blank = input.read(cx).value().is_empty()
            && self
                .composer
                .voice
                .live
                .as_ref()
                .is_some_and(|v| v.input == *input && v.result.is_none());
        editor.when(blank, |area| area.opacity(0.))
    }

    fn end_active_call(&mut self, token: &VoiceArc<RealtimeCall>, cx: &mut Context<Self>) {
        if let Some(p) = self
            .composer
            .voice
            .call
            .as_ref()
            .filter(|p| p.running && VoiceArc::ptr_eq(&p.control, token))
        {
            p.control.cancel.store(true, Order::Release);
            cx.notify();
        }
    }

    fn active_mic(&self, input: &Entity<TextareaState>, cx: &mut Context<Self>) -> Option<Button> {
        let mic = Button::new("voice.live.stop")
            .ghost()
            .rounded_full()
            .w(px(36.))
            .h(px(36.))
            .p_0()
            .icon(ShellIcon::Mic)
            .bg(cx.theme().primary)
            .text_color(cx.theme().primary_foreground);
        if let Some(p) = self
            .composer
            .voice
            .call
            .as_ref()
            .filter(|p| p.running && p.input == *input)
        {
            let token = p.control.clone();
            return Some(
                mic.accessibility_label("Stop voice chat")
                    .tooltip("Stop voice chat")
                    .on_activate(
                        token.cancel.load(Order::Acquire),
                        cx.listener(move |s, _, _, cx| {
                            s.end_active_call(&token, cx);
                        }),
                    ),
            );
        }
        let v = self
            .composer
            .voice
            .live
            .as_ref()
            .filter(|v| v.input == *input && v.result.is_none())?;
        let token = v.control.clone();
        Some(
            mic.accessibility_label("Finish dictation and keep draft")
                .tooltip("Finish dictation · Alt+V")
                .on_activate(
                    token.finish.load(Order::Acquire),
                    cx.listener(move |s, _, w, cx| {
                        if s.composer
                            .voice
                            .live
                            .as_ref()
                            .is_some_and(|v| VoiceArc::ptr_eq(&v.control, &token))
                        {
                            s.live_voice_shortcut(w, cx);
                        }
                    }),
                ),
        )
    }

    pub(in crate::ordinary_startup_view) fn cancel_dictation_button(
        &self,
        input: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let v = self
            .composer
            .voice
            .live
            .as_ref()
            .filter(|v| v.input == *input && v.result.is_none())?;
        let token = v.control.clone();
        Some(
            Button::new("voice.cancel")
                .ghost()
                .rounded_full()
                .w(px(36.))
                .h(px(36.))
                .p_0()
                .icon(ShellIcon::X)
                .accessibility_label("Cancel dictation")
                .tooltip("Cancel dictation · Esc")
                .on_activate(
                    false,
                    cx.listener(move |s, _, w, cx| {
                        if s.composer
                            .voice
                            .live
                            .as_ref()
                            .is_some_and(|v| VoiceArc::ptr_eq(&v.control, &token))
                        {
                            s.dismiss_live_voice(w, cx);
                        }
                    }),
                ),
        )
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn voice_waveform_preserves_peaks_and_edges_at_every_width() {
    let mut input = [0u8; 112];
    input[1] = 100;
    input[111] = 25;
    assert_eq!(voice_bar(&input, 0, 1), 1.);
    assert_eq!(voice_bar(&input, 0, 8), 1.);
    assert_eq!(voice_bar(&input, 7, 8), 0.5);
    assert_eq!(voice_bar(&input, 0, 200), 0.);
    assert_eq!(voice_bar(&input, 199, 200), 0.5);
    input.fill(255);
    assert_eq!(voice_bar(&input, 3, 112), 1.);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn composer_voice_reveals_graphemes_and_accepts_spoken_corrections() {
    let mut r = VoiceReveal::default();
    let text = "Go 👩🏾‍🚀 to the station";
    assert!(r.advance(text, true));
    assert!(text.starts_with(&r.visible) && r.visible.len() < text.len());
    for _ in 0..10 {
        assert!(!r.visible.ends_with('\u{200d}'));
        r.advance(text, true);
    }
    assert_eq!(r.visible, text);
    assert!(!r.advance(text, true));
    r.advance("Go home", true);
    assert!("Go home".starts_with(&r.visible));
    r.advance("Everything", false);
    assert_eq!(r.visible, "Everything");
    r.advance("", true);
    assert!(r.visible.is_empty());
}
