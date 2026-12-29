struct PromptSuggestion {
    cancel: VoiceArc<std::sync::atomic::AtomicBool>,
    input: Entity<TextareaState>,
    owner: Option<Selection>,
    original: String,
    suffix: Option<String>,
    visible: std::rc::Rc<std::cell::Cell<bool>>,
}
impl Drop for PromptSuggestion {
    fn drop(&mut self) {
        self.cancel.store(true, Order::Release);
    }
}
fn prompt_tail(text: &str) -> Option<String> {
    let line = text.lines().last()?;
    if text.ends_with('\n')
        || text.trim_start().starts_with('/')
        || line.trim().chars().count() < 6
        || line.contains(['@', '\t'])
    {
        return None;
    }
    let offset = line.char_indices().rev().nth(239).map_or(0, |(i, _)| i);
    let tail = &line[offset..];
    let lower = tail.to_ascii_lowercase();
    if [
        "secret",
        "password",
        "api_key",
        "api key",
        "bearer ",
        "token=",
        "sk-",
        "private key",
        "://",
    ]
    .iter()
    .any(|x| lower.contains(x))
        || tail
            .split_whitespace()
            .any(|s| s.len() > 36 && s.is_ascii())
    {
        return None;
    }
    Some(tail.to_owned())
}
impl OrdinaryStartupView {
    fn suggestible(
        &self,
        input: &Entity<TextareaState>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let voice = &self.composer.voice;
        if !voice.autocomplete
            || voice.call.is_some()
            || voice.live.is_some()
            || !w.is_window_active()
            || !self.voice_target().is_some_and(|(i, _)| i == *input)
            || input.update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
        {
            return false;
        }
        let i = input.read(cx);
        let end = i.text().len();
        i.focus_handle(cx).is_focused(w)
            && i.presentation().is_editable()
            && !i.has_multiple_selections()
            && i.selected_range() == (end..end)
    }
    pub(in crate::ordinary_startup_view) fn prompt_changed(
        &mut self,
        input: &Entity<TextareaState>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.voice.suggestion = None;
        if !self.suggestible(input, w, cx) {
            return;
        }
        let original = input.read(cx).value().to_string();
        let Some(prefix) = prompt_tail(&original) else {
            return;
        };
        let token = VoiceArc::new(std::sync::atomic::AtomicBool::new(false));
        self.composer.voice.suggestion = Some(PromptSuggestion {
            input: input.clone(),
            owner: self.selected.clone(),
            original,
            cancel: token.clone(),
            suffix: None,
            visible: Default::default(),
        });
        let profile = self.saved.profile.clone();
        cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(650))
                .await;
            if token.load(Order::Acquire)
                || !this
                    .update_in(cx, |s, w, cx| s.same_suggestion(&token, w, cx))
                    .unwrap_or(false)
            {
                return;
            }
            let worker = token.clone();
            let suffix = cx
                .background_executor()
                .spawn(async move { profile.suggest_prompt(&prefix, &worker) })
                .await;
            let _ = this.update_in(cx, |s, w, cx| {
                if s.same_suggestion(&token, w, cx) {
                    if let Some(g) = s.composer.voice.suggestion.as_mut() {
                        g.suffix = suffix.filter(|t| {
                            g.original.encode_utf16().count() + t.encode_utf16().count() <= 16000
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    fn same_suggestion(
        &self,
        token: &VoiceArc<std::sync::atomic::AtomicBool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.composer.voice.suggestion.as_ref().is_some_and(|g| {
            VoiceArc::ptr_eq(&g.cancel, token)
                && g.owner == self.selected
                && g.input.read(cx).value().as_ref() == g.original
                && self.suggestible(&g.input, w, cx)
        })
    }
    pub(in crate::ordinary_startup_view) fn dismiss_prompt_hint(
        &mut self,
        input: &Entity<TextareaState>,
    ) {
        if self
            .composer
            .voice
            .suggestion
            .as_ref()
            .is_some_and(|g| g.input == *input)
        {
            self.composer.voice.suggestion = None;
        }
    }
    pub(in crate::ordinary_startup_view) fn prompt_hint_key(
        &mut self,
        input: &Entity<TextareaState>,
        key: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(g) = self
            .composer
            .voice
            .suggestion
            .as_ref()
            .filter(|g| g.input == *input)
        else {
            return false;
        };
        let m = &key.modifiers;
        let accept = key.key == "tab" && !m.shift && !m.platform && !m.alt && !m.control;
        let shown = g.visible.get() && g.suffix.is_some() && self.same_suggestion(&g.cancel, w, cx);
        let Some(g) = self.composer.voice.suggestion.take() else {
            return false;
        };
        cx.notify();
        if !shown {
            return false;
        }
        if accept {
            let suffix = g.suffix.as_deref().unwrap_or_default().to_owned();
            input.update(cx, |i, cx| {
                let _ = i.paste_snapshot_bounded(suffix, 16000, w, cx);
            });
        }
        accept || key.key == "escape"
    }
    pub(in crate::ordinary_startup_view) fn prompt_hint(
        &self,
        input: &Entity<TextareaState>,
        cx: &App,
    ) -> Option<AnyElement> {
        let g = self
            .composer
            .voice
            .suggestion
            .as_ref()
            .filter(|g| g.input == *input && g.owner == self.selected)?;
        let text = g.suffix.clone()?;
        let flag = g.visible.clone();
        let input = input.clone();
        let color = cx.theme().muted_foreground.opacity(0.72);
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, cx| {
                    flag.set(false);
                    let i = input.read(cx);
                    let end = i.text().len();
                    if !i.focus_handle(cx).is_focused(w)
                        || i.selected_range() != (end..end)
                        || i.has_multiple_selections()
                    {
                        return;
                    }
                    let Some(layout) = i.prepaint_caret_geometry() else {
                        return;
                    };
                    let mut caret = layout.cursor_bounds();
                    caret.origin += layout.scroll_offset();
                    let x = caret.origin.x + caret.size.width + px(1.);
                    let style = w.text_style();
                    let run = TextRun {
                        len: text.len(),
                        font: style.font(),
                        color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line =
                        w.text_system()
                            .shape_line(text.clone().into(), px(14.), &[run], None);
                    if x + line.width > bounds.right()
                        || caret.origin.y < bounds.top()
                        || caret.bottom() > bounds.bottom()
                    {
                        return;
                    }
                    let y = caret.origin.y + (caret.size.height - layout.line_height()) * 0.5;
                    flag.set(
                        line.paint(
                            point(x, y),
                            layout.line_height(),
                            TextAlign::Left,
                            None,
                            w,
                            cx,
                        )
                        .is_ok(),
                    );
                },
            )
            .absolute()
            .size_full()
            .into_any_element(),
        )
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn composer_suggestions_bound_draft_context() {
    assert_eq!(
        prompt_tail("previous line\nhelp me write").as_deref(),
        Some("help me write")
    );
    assert!(prompt_tail("/command private").is_none());
    assert!(prompt_tail("my password is 123").is_none());
    assert_eq!(prompt_tail(&"字".repeat(300)).unwrap().chars().count(), 240);
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn composer_voice_cumulative_patch() {
    let p = DictatedRange {
        original: "Fix old now".into(),
        expected: "Fix old now".into(),
        range: 4..7,
        caret: 4..7,
    };
    assert_eq!(p.compose("the").unwrap().0, "Fix the now");
    assert_eq!(p.compose("the test").unwrap().0, "Fix the test now");
    assert!(p.compose(&"🎤".repeat(8000)).is_none());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn composer_voice_preserves_both_sides_of_a_spoken_edit() {
    for (draft, at, spoken, result, caret) in [
        ("Build now",6,"a chart","Build a chart now",13),
        ("Build now",5," a chart ","Build a chart now",13),
        ("today",0,"Ship","Ship today",4),
        ("Send ().",6,"hello","Send (hello).",11),
        ("Hello world",5,",","Hello, world",6),
        ("打开文件",6,"这个","打开这个文件",12),
        ("🎤\nText",5,"Ready?","🎤\nReady? Text",11),
    ] {
        let patch=DictatedRange {original:draft.into(),expected:draft.into(),range:at..at,caret:at..at};
        assert_eq!(patch.compose(spoken),Some((result.into(),caret)));
        assert!(patch.compose("  ").is_none());
    }
}

#[cfg(all(test, windows))]
mod prompt_window_tests {
    use ::core::prelude::v1::test;
    use super::{DictatedRange,TextareaState};
    use gpui_kit::{Entity, Render, Window, WindowOptions, Context, IntoElement, Styled, ParentElement, AppContext, div};
    use gpui_kit::component::input::Textarea;
    struct Field(Entity<TextareaState>);
    impl Render for Field {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(Textarea::new(&self.0))
        }
    }
    #[gpui_kit::test]
    fn composer_voice_window_revises_and_preserves_manual_edits(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, fixture) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let input = cx.new(|cx| TextareaState::new(window, cx));
                cx.new(|_| Field(input))
            })
            .unwrap()
        });
        let input = cx.update(|cx| fixture.read(cx).0.clone());
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            input.update(cx, |i, cx| {
                i.set_value("Build", window, cx);
                i.focus(window, cx);
                i.set_selected_range(5..5, cx);
            });
            let mut patch = DictatedRange {
                original: "Build".into(),
                expected: "Build".into(),
                range: 5..5,
                caret: 5..5,
            };
            assert!(patch.apply(&input, Some("a ch"), window, cx));
            assert!(patch.apply(&input, Some("a chart"), window, cx));
            assert_eq!(input.read(cx).value(), "Build a chart");
            assert!(patch.apply(&input, None, window, cx));
            assert_eq!(input.read(cx).value(), "Build");
            assert_eq!(input.read(cx).selected_range(), 5..5);
            assert!(patch.apply(&input, Some("a chart"), window, cx));
            input.update(cx, |i, cx| i.set_value("manual edit", window, cx));
            assert!(!patch.apply(&input, None, window, cx));
            assert!(!patch.apply(&input, Some("late"), window, cx));
            assert_eq!(input.read(cx).value(), "manual edit");
            let long = "x".repeat(15_996);
            input.update(cx, |i,cx| {
                i.set_value(long.clone(), window, cx);
                i.set_selected_range(long.len()..long.len(), cx);
            });
            let mut draft = super::VoiceDraft {
                hosted:false,
                input: input.clone(), revision:0, owner: None,
                patch:Some(DictatedRange {
                    original: long.clone(), expected:long.clone(),
                    range:long.len()..long.len(), caret:long.len()..long.len(),
                }),
                control:Default::default(), result:None, warning:"",
            };
            assert_eq!(draft.revise("go", window, cx), super::TranscriptPlacement::Applied);
            assert_eq!(draft.revise("go now", window, cx), super::TranscriptPlacement::Review);
            assert_eq!(input.read(cx).value().as_ref(), long.as_str());
            assert!(draft.patch.is_none() && !draft.warning.is_empty());
        })
        .unwrap();
    }
}
