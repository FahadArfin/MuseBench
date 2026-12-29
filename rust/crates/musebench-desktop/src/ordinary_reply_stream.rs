//! Ephemeral reply rows are children of the ordinary history list. They never
//! enter saved history, export, search, prompt context or the clipboard model.
use super::*;
use unicode_segmentation::UnicodeSegmentation as _;

const READ_AHEAD: usize = 320;
const PAGE: usize = 4096;
const TICK: Duration = Duration::from_millis(25);
const INK_SETTLE: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(super) struct ReplyText {
    body: String,
    shown: usize,
    starts: Vec<usize>,
    last: Option<Instant>,
    // Independent tails let each burst settle, even if another delta arrives
    // during the fade. At most four paint steps fit into INK_SETTLE.
    fresh: Vec<(usize, usize, Instant)>,
    fast: bool,
    finished: bool,
}

impl ReplyText {
    pub(super) fn append(&mut self, suffix: &str) {
        self.body.push_str(suffix);
    }

    pub(super) fn replace(&mut self, snapshot: &str) {
        if let Some(delta) = snapshot.strip_prefix(&self.body) {
            self.body.push_str(delta);
        } else {
            // An MSP correction can replace an earlier prefix. Invalidate all
            // byte offsets rather than appending an unrelated new response.
            self.clear();
            self.append(snapshot);
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn finish(&mut self) {
        self.finished = true;
        self.fresh.clear();
        self.reveal(self.body.len());
    }

    fn reveal(&mut self, end: usize) {
        if end <= self.shown {
            return;
        }
        if self.starts.is_empty() {
            self.starts.push(0);
        }
        // Keep layout bounded for long replies, preferring a paragraph edge.
        // A sealed page never changes shape as the next one fills.
        while let Some(start) = self.starts.last().copied() {
            if end - start <= PAGE {
                break;
            }
            let section = &self.body[start..end];
            let hi = section.floor_char_boundary(PAGE);
            let split = section[..hi]
                .rfind('\n')
                .filter(|i| *i >= PAGE / 2)
                .map(|i| i + 1)
                .or_else(|| {
                    section[..hi]
                        .rfind(' ')
                        .filter(|i| *i >= PAGE / 2)
                        .map(|i| i + 1)
                })
                .unwrap_or_else(|| {
                    section
                        .grapheme_indices(true)
                        .map(|(i, _)| i)
                        .take_while(|i| *i <= hi)
                        .last()
                        .filter(|i| *i > 0)
                        .unwrap_or(hi)
                });
            self.starts.push(start + split);
        }
        self.shown = end;
    }

    // First text paints immediately. Smooth modest bursts, spend at most a few
    // frames catching up, and never hold a completed answer behind playback.
    fn advance(&mut self, now: Instant, animate: bool) -> bool {
        let remaining = self.body.len() - self.shown;
        if !animate || self.finished || remaining > PAGE {
            self.fresh.clear();
        } else {
            self.fresh.retain(|&(_, _, at)| now.saturating_duration_since(at) < INK_SETTLE);
        }
        if remaining == 0 {
            return !self.fresh.is_empty();
        }
        if !animate || self.finished || remaining > PAGE {
            self.reveal(self.body.len());
            self.last = Some(now);
            return false;
        }
        let elapsed = self.last.map_or(TICK, |t| now.saturating_duration_since(t));
        if elapsed < TICK {
            return true;
        }
        self.fast = remaining > READ_AHEAD || self.fast && remaining > 70;
        let frames = (elapsed.as_millis() / TICK.as_millis()).clamp(1, 4) as usize;
        let bytes = if self.fast {
            remaining.div_ceil(2)
        } else {
            remaining.div_ceil(4).max(8)
        };
        let target = bytes * frames;
        let rest = &self.body[self.shown..];
        let step = if target >= remaining {
            remaining
        } else if rest.as_bytes()[target - 1].is_ascii() && rest.as_bytes()[target].is_ascii() {
            // Two adjacent ASCII bytes always break, except inside CRLF.
            target + usize::from(&rest.as_bytes()[target - 1..=target] == b"\r\n")
        } else {
            rest.grapheme_indices(true)
                .find(|(i, _)| *i >= target)
                .map_or(remaining, |(i, _)| i)
        };
        // Finish a nearby word instead of painting its last few letters alone.
        // Never wait for the network, cross a line, or guess a Unicode break.
        let step = if !self.fast && step > 8 && step < remaining && rest.as_bytes()[step - 1].is_ascii_alphanumeric() {
            let suffix = &rest.as_bytes()[step..];
            let letters = suffix.iter().take(6).take_while(|b| b.is_ascii_alphanumeric()).count();
            if suffix.get(letters).is_some_and(u8::is_ascii_whitespace) {
                step + letters
            } else {
                step
            }
        } else {
            step
        };
        self.fresh.push((self.shown, self.shown + step, now));
        self.reveal(self.shown + step);
        self.last = Some(now);
        true
    }

    fn ink(&self, page: usize, now: Instant) -> impl Iterator<Item = (std::ops::Range<usize>, f32)> + '_ {
        let offset = self.starts.get(page).copied().unwrap_or(self.shown);
        self.fresh.iter().filter_map(move |&(start, end, at)| {
            if page + 1 != self.starts.len() || end <= offset { return None; }
            let age = now.saturating_duration_since(at).as_secs_f32() / INK_SETTLE.as_secs_f32();
            if age >= 1. { return None; }
            Some((start.saturating_sub(offset)..end - offset, 1. - 0.28 * (1. - age).powi(2)))
        })
    }

    pub(super) fn visible(&self) -> &str {
        &self.body[..self.shown]
    }

    fn page(&self, ix: usize) -> Option<&str> {
        let lo = *self.starts.get(ix)?;
        let hi = self.starts.get(ix + 1).copied().unwrap_or(self.shown);
        self.visible().get(lo..hi)
    }
}

pub(super) struct LiveReply<'a> {
    pub inline: bool,
    pub prompt: Option<&'a str>,
    pub reply: &'a ReplyText,
}

impl OrdinaryStartupView {
    pub(super) fn sync_reply_rows(&mut self, w: &Window, cx: &App) -> bool {
        let animate = w.is_window_active()
            && w.is_visible()
            && !cx.reduce_motion()
            && !cx.theme().motion.duration_normal.is_zero();
        let stream = if self.after.is_none() && !self.at_search_hit {
            self.local_cli.live_reply_text(&self.selected)
        } else {
            None
        };
        let (count, visible) = if let Some(reply) = stream {
            if reply.advance(Instant::now(), animate) {
                w.request_animation_frame();
            }
            let pages = reply.starts.len().max(1);
            let shown = reply.shown;
            let prompt = self
                .local_cli
                .live_reply(&self.selected, &self.messages)
                .is_some_and(|r| r.prompt.is_some());
            (pages + usize::from(prompt), shown)
        } else {
            (0, 0)
        };
        self.history_viewport.sync_live_rows(count, visible);
        count > 0
    }

    #[cfg(all(test, feature = "standalone", debug_assertions))]
    pub(in crate::ordinary_startup_view) fn fixture_live_reply(&self) -> Option<&str> {
        let body = self.local_cli.live_reply(&self.selected, &self.messages)?.reply.visible();
        (!body.is_empty()).then_some(body)
    }

    pub(super) fn reply_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(live) = self.local_cli.live_reply(&self.selected, &self.messages) else {
            return div().into_any_element();
        };
        if let (0, Some(prompt)) = (index, live.prompt) {
            let copy = prompt.to_owned();
            return div()
                .w_full()
                .pb_2()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div().w_full().flex().justify_end().child(
                        div()
                            .id("chat.outgoing")
                            .role(Role::Group)
                            .aria_label("Your message")
                            .max_w(relative(0.86))
                            .min_w_0()
                            .px(px(17.))
                            .py(px(11.))
                            .rounded(px(18.))
                            .bg(cx.theme().muted)
                            .text_size(px(14.))
                            .line_height(relative(1.7))
                            .child(prompt.to_owned()),
                    ),
                )
                .child(
                    div().flex().justify_end().child(
                        Button::new("chat.outgoing.copy")
                            .ghost()
                            .compact()
                            .icon(ShellIcon::Copy)
                            .accessibility_label("Copy message")
                            .tooltip("Copy message")
                            .on_activate(
                                false,
                                cx.listener(move |_, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        copy.clone(),
                                    ));
                                }),
                            ),
                    ),
                )
                .into_any_element();
        }
        let page = index.saturating_sub(usize::from(live.prompt.is_some()));
        let mut row = div().w_full().flex().flex_col();
        if page == 0 {
            row = row.children(self.transcript_activity(cx));
        }
        let Some(text) = live.reply.page(page) else {
            return row.into_any_element();
        };
        let mut body = div()
            .id(("chat.streaming-reply", page))
            .role(Role::Group)
            .aria_label("Muse reply")
            .w_full()
            .min_w_0()
            .text_size(px(15.))
            .line_height(relative(1.65));
        if page == 0 {
            body = body.pt_2();
        }
        if page + 1 == live.reply.starts.len() {
            body = body.pb_4();
        }
        // One text run preserves wrapping and bidi layout. No fake cursor is
        // inserted into the received text.
        let mut run = StyledText::new(text.to_owned());
        if !live.reply.fresh.is_empty() && page + 1 == live.reply.starts.len() {
            run = run.with_highlights(live.reply.ink(page, Instant::now()).map(|(range, alpha)| {
                (range, HighlightStyle {
                    color: Some(cx.theme().foreground.opacity(alpha)),
                    ..Default::default()
                })
            }));
        }
        row.child(body.child(run)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn reply_stream_keeps_crlf_and_combining_marks_together() {
        for (suffix, expected) in [("\r\n", "\r\n"), ("a\u{301}", "a\u{301}"), ("ab", "a")] {
            let mut text = ReplyText::default();
            text.append(&format!("1234567{suffix} tail"));
            text.advance(Instant::now(), true);
            assert_eq!(text.visible(), format!("1234567{expected}"));
        }
    }

    #[::core::prelude::v1::test]
    fn reply_stream_respects_graphemes_bursts_and_completion() {
        let mut text = ReplyText::default();
        let t = Instant::now();
        let whole = "Type 👩🏽‍💻 e\u{301} · مرحبًا · 世界\n".repeat(42);
        text.append(&whole);
        assert!(text.advance(t, true));
        assert!(!text.visible().is_empty());
        for frame in 1..=16 {
            let n = text.visible().len();
            assert!(n == whole.len() || whole.grapheme_indices(true).any(|(i, _)| i == n));
            if !text.advance(t + TICK * frame, true) {
                break;
            }
        }
        assert_eq!(text.visible(), whole);
        text.append(" complete");
        text.finish();
        assert_eq!(text.visible(), format!("{whole} complete"));
    }

    #[::core::prelude::v1::test]
    fn reply_stream_animates_only_fresh_ink_and_sleeps_after_the_last_frame() {
        let mut text = ReplyText::default();
        let t = Instant::now();
        text.append("Hello");
        assert!(text.advance(t, true));
        let first = text.ink(0, t).next().unwrap();
        assert_eq!(first.0, 0..5);
        assert!(first.1 > 0.5 && first.1 < 1.);
        assert!(text.ink(0, t + TICK * 2).next().unwrap().1 > first.1);
        assert!(!text.advance(t + TICK * 4, true));
        assert!(text.ink(0, t + TICK * 4).next().is_none());
        text.replace("Hello");
        assert!(!text.advance(t + TICK * 5, true));
        text.append(" there");
        assert!(text.advance(t + TICK * 6, true));
        assert_eq!(text.ink(0, t + TICK * 6).next().unwrap().0, 5..11);
        assert!(!text.advance(t + TICK * 6, false));
        assert!(text.ink(0, t + TICK * 6).next().is_none());
        assert_eq!(text.visible(), "Hello there");
    }

    #[::core::prelude::v1::test]
    fn reply_stream_settles_neighboring_bursts_independently() {
        let mut text = ReplyText::default();
        let t = Instant::now();
        text.append("Ready");
        text.advance(t, true);
        text.append(" now");
        text.advance(t + TICK, true);
        let runs = text.ink(0, t + TICK).collect::<Vec<_>>();
        assert_eq!(runs[0].0, 0..5);
        assert_eq!(runs[1].0, 5..9);
        assert!(runs[0].1 > runs[1].1);
        text.advance(t + INK_SETTLE, true);
        assert_eq!(text.ink(0, t + INK_SETTLE).count(), 1);
        text.finish();
        assert_eq!(text.ink(0, t + INK_SETTLE).count(), 0);
    }

    #[::core::prelude::v1::test]
    fn reply_stream_reduced_motion_correction_and_long_snapshots_are_lossless() {
        let mut text = ReplyText::default();
        let t = Instant::now();
        text.replace("Initial answer");
        text.advance(t, false);
        assert_eq!(text.visible(), "Initial answer");
        text.replace("Corrected 🧭");
        text.advance(t, false);
        assert_eq!(text.visible(), "Corrected 🧭");
        let full = format!("Corrected 🧭{}", "hello\n東京🙂".repeat(8000));
        text.replace(&full);
        assert!(!text.advance(t, true));
        assert!(text.starts.len() > 2);
        assert_eq!(
            (0..text.starts.len())
                .map(|i| text.page(i).unwrap())
                .collect::<String>(),
            full
        );
        assert!(text.starts.windows(2).all(|p| p[1] - p[0] <= PAGE));
    }
}
