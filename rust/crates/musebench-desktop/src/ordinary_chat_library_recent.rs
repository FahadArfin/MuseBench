//! Window-local query recall. No profile writes, result snapshots or diagnostics.
use super::*;

const LIMIT: usize = 6;

#[derive(Default)]
pub(super) struct Recent {
    pub(super) expanded: bool,
    owner: std::sync::Weak<OrdinaryProfile>,
    project: Option<String>,
    local: bool,
    queries: Vec<String>,
}

impl Recent {
    fn belongs_to(&self, view: &OrdinaryStartupView) -> bool {
        self.owner.ptr_eq(&Arc::downgrade(&view.saved.profile))
            && self.project.as_deref() == view.selected.as_ref().map(|s| s.project_id.as_str())
            && self.local == view.chat_library.current_project
    }

    fn remember(&mut self, text: &str) {
        // Conservative exclusion of links, structured credentials, pasted
        // multiline content, long opaque values and directional controls.
        let query = text.trim();
        if query.is_empty()
            || text.chars().any(char::is_control)
            || query.encode_utf16().count() > 200
            || query
                .split_whitespace()
                .any(|word| word.chars().count() > 32)
            || !query
                .chars()
                .all(|c| c.is_alphanumeric() || " ._+-#".contains(c))
        {
            return;
        }
        let key: String = query
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        if [
            "password",
            "passphrase",
            "credential",
            "secret",
            "token",
            "bearer",
            "apikey",
            "privatekey",
            "authorization",
            "accesskey",
        ]
        .iter()
        .any(|part| key.contains(*part))
            || query.split_whitespace().any(|word| {
                let lower = word.to_ascii_lowercase();
                ["sk-", "ghp_", "github_pat_", "akia", "xoxb-", "www."]
                    .iter()
                    .any(|prefix| lower.starts_with(*prefix))
            })
        {
            return;
        }
        self.queries.retain(|old| old != query);
        self.queries.insert(0, query.to_owned());
        self.queries.truncate(LIMIT);
    }
}

impl OrdinaryStartupView {
    pub(super) fn remember_library_search(&mut self, cx: &App) {
        if !self.chat_library.recent.belongs_to(self) {
            self.chat_library.recent = Recent {
                owner: Arc::downgrade(&self.saved.profile),
                project: self.selected.as_ref().map(|s| s.project_id.clone()),
                local: self.chat_library.current_project,
                ..Default::default()
            };
        }
        let query = self.chat_library.query.read(cx).value();
        self.chat_library.recent.remember(query.as_ref());
    }

    fn recent_searches_visible(&self) -> bool {
        let library = &self.chat_library;
        self.section == Section::Code
            && library.visible
            && !self.closing
            && !self.temporary_chat.open()
            && library.selected.is_none()
            && library.reading.is_none()
            && library.removal.is_none()
            && !library.recent.queries.is_empty()
            && library.recent.belongs_to(self)
    }

    pub(super) fn render_recent_searches(
        &self,
        mut panel: Div,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if !self.recent_searches_visible() {
            return panel;
        }
        let generation = self.chat_library.generation;
        let recent = &self.chat_library.recent;
        let expanded = recent.expanded;
        panel = panel.child(
            Button::new("ordinary.search.recents")
                .label(if expanded {
                    "Hide recent searches"
                } else {
                    "Recent searches"
                })
                .on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        if v.chat_library.generation == generation
                            && v.recent_searches_visible()
                            && !v.busy()
                        {
                            v.chat_library.recent.expanded = !expanded;
                            cx.notify();
                        }
                    }),
                ),
        );
        if !expanded {
            return panel;
        }

        panel = panel
            .child(div().child("This window only. Choose a query to review it before searching."))
            .child(
                Button::new("ordinary.search.clear-history")
                    .label("Clear search history")
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, _, cx| {
                            if v.chat_library.generation == generation
                                && v.recent_searches_visible()
                                && v.chat_library.recent.expanded
                                && !v.busy()
                            {
                                v.chat_library.recent = Recent::default();
                                cx.notify();
                            }
                        }),
                    ),
            );
        for (i, query) in recent.queries.iter().enumerate() {
            panel = panel.child(
                Button::new(("ordinary.search.recall", i))
                    .label(query.clone())
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, w, cx| {
                            if v.busy()
                                || v.chat_library.generation != generation
                                || !v.recent_searches_visible()
                                || !v.chat_library.recent.expanded
                                || v.chat_library
                                    .query
                                    .update(cx, |f, cx| f.marked_text_range(w, cx).is_some())
                            {
                                return;
                            }
                            let library = &mut v.chat_library;
                            let Some(text) = library.recent.queries.get(i).cloned() else {
                                return;
                            };
                            library.reset_review();
                            library.matches = None;
                            library.forget_global_results();
                            library.notice = "Review the query and press Enter to search.".into();
                            library.query.update(cx, |input, cx| {
                                input.set_value(text, w, cx);
                                input.focus(w, cx);
                            });
                            cx.notify();
                        }),
                    ),
            );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn recent_library_queries_are_bounded_and_most_recent_first() {
        let mut recent = Recent::default();
        for i in 0..=LIMIT {
            recent.remember(&format!("review {i}"));
        }
        recent.remember("  review 1 ");
        assert_eq!(recent.queries.len(), LIMIT);
        assert_eq!(recent.queries[0], "review 1");
        assert_eq!(recent.queries[1], format!("review {LIMIT}"));
        assert!(!recent.queries.iter().any(|q| q == "review 0"));
        assert_eq!(
            recent
                .queries
                .iter()
                .filter(|q| q.as_str() == "review 1")
                .count(),
            1
        );
    }

    #[::core::prelude::v1::test]
    fn recent_library_queries_skip_links_credentials_and_pasted_controls() {
        let mut recent = Recent::default();
        recent.remember("café 版本 2.0");
        for query in [
            " ",
            "musebench://chat/123",
            "https://example.org",
            "API_KEY example",
            "Bearer example",
            "name@example.org",
            "sk-example",
            "line\nbreak",
            "a\u{202e}b",
            &"x".repeat(33),
            &"test ".repeat(42),
        ] {
            recent.remember(query);
        }
        assert_eq!(recent.queries, ["café 版本 2.0"]);
    }
}
