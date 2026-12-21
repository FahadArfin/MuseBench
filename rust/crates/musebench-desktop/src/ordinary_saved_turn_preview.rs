use super::*;

const PAGE_BYTES: usize = 4096;

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Checking,
    Probe(&'static str),
    Started,
    Accepted,
}
impl Stage {
    pub(super) fn notice(self) -> &'static str {
        match self {
            Self::Checking => "Checking Muse CLI and the project settings…",
            Self::Probe(message) => message,
            Self::Started => "Muse CLI started. Waiting for the provider to accept the input…",
            Self::Accepted => "Muse accepted the prompt. Waiting for its response…",
        }
    }
}

// One writer and one GPUI consumer per owned run. The parser bounds the
// complete response, so a delayed or hidden window cannot grow this beyond
// the original 200,000 UTF-16-unit limit or accumulate per-event objects.
#[derive(Default)]
pub(super) struct Update {
    pub stage: Option<Stage>,
    pub text: String,
    pub closed: bool,
}
impl Update {
    pub(super) fn accept(&mut self, event: SavedTurnProgress<'_>) {
        match event {
            SavedTurnProgress::Checking => self.stage = Some(Stage::Checking),
            SavedTurnProgress::Probe(stage) | SavedTurnProgress::ReadinessFailed { message: stage, .. } => self.stage = Some(Stage::Probe(stage)),
            SavedTurnProgress::Started => self.stage = Some(Stage::Started),
            SavedTurnProgress::Accepted => self.stage = Some(Stage::Accepted),
            SavedTurnProgress::Output(suffix) => self.text.push_str(suffix),
        }
    }
}

// The final page follows the stream until the reader chooses an earlier
// page. Only the selected page is cloned for display and accessibility.
#[derive(Default)]
pub(super) struct ResponsePreview {
    pages: Vec<String>,
    selected: Option<usize>,
}
impl ResponsePreview {
    pub(super) fn append(&mut self, mut suffix: &str) {
        while !suffix.is_empty() {
            let page = self.pages.last_mut();
            let Some(page) =
                page.filter(|p| PAGE_BYTES - p.len() >= suffix.chars().next().unwrap().len_utf8())
            else {
                self.pages.push(String::with_capacity(PAGE_BYTES));
                continue;
            };
            let mut n = (PAGE_BYTES - page.len()).min(suffix.len());
            while !suffix.is_char_boundary(n) {
                n -= 1;
            }
            page.push_str(&suffix[..n]);
            suffix = &suffix[n..];
        }
    }
    fn current(&self) -> usize {
        self.selected
            .unwrap_or_else(|| self.pages.len().saturating_sub(1))
    }
    fn move_page(&mut self, previous: bool) {
        let i = self.current();
        self.selected = if previous {
            Some(i.saturating_sub(1))
        } else if i + 2 >= self.pages.len() {
            None
        } else {
            Some(i + 1)
        };
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn restricted_response_preview(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let cli = &self.local_cli;
        let owner = cli.owner.as_ref()?;
        let signal = cli.turn.stop_signal()?;
        if self.selected.as_ref() != Some(owner)
            || cli.turn.reviewer_active
            || signal.load(Ordering::Acquire)
            || cli
                .navigation
                .as_ref()
                .is_some_and(|grant| !grant.is_active())
            || cli
                .access
                .as_ref()
                .is_some_and(|access| !access.connection.is_connected())
        {
            return None;
        }
        let model = &cli.turn.preview;
        let index = model.current();
        let page = model.pages.get(index)?.clone();
        let mut panel = div()
            .id("ordinary.saved.turn.preview")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .id("ordinary.saved.turn.preview.heading")
                    .role(Role::Heading)
                    .aria_label("Live Muse response")
                    .child("Live Muse response"),
            )
            .child(
                div()
                    .id("ordinary.saved.turn.preview.body")
                    .role(Role::Group)
                    .aria_label(page.clone())
                    .max_h(px(120.))
                    .overflow_y_scroll()
                    .child(page),
            );
        if model.pages.len() > 1 {
            let mut controls =
                div()
                    .flex()
                    .gap_2()
                    .child(format!("Page {} of {}", index + 1, model.pages.len()));
            for (previous, id, label, disabled) in [
                (
                    true,
                    "ordinary.saved.turn.preview.previous",
                    "Previous response page",
                    index == 0,
                ),
                (
                    false,
                    "ordinary.saved.turn.preview.next",
                    "Next response page",
                    index + 1 >= model.pages.len(),
                ),
            ] {
                let owner = owner.clone();
                let expected = signal.clone();
                controls = controls.child(Button::new(id).label(label).on_activate(
                    disabled,
                    cx.listener(move |v, _, _, cx| {
                        if v.selected.as_ref() == Some(&owner)
                            && v.local_cli.turn.matches(&expected)
                        {
                            v.local_cli.turn.preview.move_page(previous);
                            cx.notify();
                        }
                    }),
                ));
            }
            panel = panel.child(controls);
        }
        Some(div().child(panel))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn coalesced_unicode_keeps_every_byte_and_leaves_the_readers_page_selected() {
        let mut pending = Update::default();
        let expected = format!(
            "{}🧭{}Ω",
            "x".repeat(PAGE_BYTES - 1),
            "界".repeat(PAGE_BYTES)
        );
        pending.accept(SavedTurnProgress::Accepted);
        for chunk in [
            expected.get(..PAGE_BYTES - 1).unwrap(),
            &expected[PAGE_BYTES - 1..],
        ] {
            pending.accept(SavedTurnProgress::Output(chunk));
        }
        let mut view = ResponsePreview::default();
        view.append(&pending.text);
        assert_eq!(view.pages.concat(), expected);
        assert!(
            view.pages
                .iter()
                .all(|p| p.len() <= PAGE_BYTES && !p.is_empty())
        );
        let tail = view.current();
        view.move_page(true);
        let parked = view.current();
        assert!(parked < tail);
        view.append(&"東京".repeat(PAGE_BYTES));
        assert_eq!(view.current(), parked);
        while view.selected.is_some() {
            view.move_page(false);
        }
        assert_eq!(view.current(), view.pages.len() - 1);
    }
}
