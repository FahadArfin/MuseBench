use musebench_platform::ordinary_profile::SavedCustomize;

#[derive(Clone, PartialEq)]
struct LessonSource {
    id: String,
    role: String,
    text: String,
}

fn lesson_matches(row: &serde_json::Value, query: &str) -> bool {
    query.is_empty()
        || ["title", "text", "applicability"].iter().any(|key| {
            row[*key]
                .as_str()
                .is_some_and(|s| s.to_lowercase().contains(query))
        })
}

fn lesson_seed(row: &serde_json::Value) -> Option<(String, String)> {
    let title = row["title"].as_str()?;
    let body = row["text"].as_str()?;
    let applies = row["applicability"].as_str()?;
    let source = ["id", "sourceTaskId", "sourceMessageId", "revision"]
        .map(|key| row[key].as_str().unwrap_or_default());
    if title.trim().is_empty()
        || title.encode_utf16().count() > 100
        || title.chars().any(char::is_control)
        || body.trim().is_empty()
        || body.encode_utf16().count() > 1500
        || body.contains('\0')
        || applies.trim().is_empty()
        || applies.encode_utf16().count() > 200
        || applies.contains('\0')
        || source
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 512 || s.chars().any(char::is_control))
    {
        return None;
    }
    let [lesson, chat, message, revision] = source;
    Some((
        title.to_owned(),
        format!(
            "{body}\n\nApplicability: {applies}\nSource: MuseBench lesson {lesson}, chat {chat}, message {message}, revision {revision}"
        ),
    ))
}

impl OrdinaryStartupView {
    pub(super) fn lesson_source_visible(&self) -> bool {
        self.section == Section::Code && self.navigation.lesson.source.is_some()
    }

    fn read_lesson_source(
        &mut self,
        review: Arc<SavedProjectLessons>,
        id: String,
        expected: Option<Arc<LessonSource>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = self.selected.clone().filter(|o| {
            Some(o) == self.saved.sidebar.active.as_ref()
                && Some(o) == self.navigation.lesson.selection.as_ref()
        }) else {
            return;
        };
        if self.busy()
            || self.section != Section::Code
            || self.navigation.lesson.message.is_some()
            || !self
                .navigation
                .lesson
                .review
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(r, &review))
            || expected.as_ref().is_some_and(|prior| {
                prior.id != id
                    || !self
                        .navigation
                        .lesson
                        .source
                        .as_ref()
                        .is_some_and(|s| Arc::ptr_eq(s, prior))
            })
        {
            return;
        }
        let target = owner.clone();
        let profile = self.saved.profile.clone();
        let check = review.clone();
        let generation = self.saved.generation.clone();
        let previous = self.navigation.lesson.source.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(15);
            let (role, text) = check.lesson_source(&id, deadline)?;
            let source = LessonSource { id, role, text };
            let seed = if let Some(prior) = expected {
                if *prior != source || !check.promotable(&source.id) {
                    return Err(ColdComposerError::Stale);
                }
                let row = check
                    .lessons()
                    .iter()
                    .find(|r| r["id"] == source.id)
                    .ok_or(ColdComposerError::Stale)?;
                let (title, instructions) =
                    lesson_seed(row).ok_or(ColdComposerError::Unsupported)?;
                let customize = SavedCustomize::open(
                    profile,
                    &target.project_id,
                    target.task_id.as_deref(),
                    deadline,
                )?;
                Some((title, instructions, customize))
            } else {
                None
            };
            Ok::<_, ColdComposerError>((source, seed))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                view.loading = false;
                cx.notify();
                if view.closing || view.opening || view.section != Section::Code
                    || view.saved.generation != generation || view.selected.as_ref() != Some(&owner)
                    || view.saved.sidebar.active.as_ref() != Some(&owner)
                    || !view.navigation.lesson.review.as_ref().is_some_and(|r| Arc::ptr_eq(r, &review))
                    || previous != view.navigation.lesson.source { return; }
                match result {
                    Ok((_, Some((title, instructions, customize)))) => {
                        view.open_sourced_skill(instructions, Some(title), customize, w, cx);
                    }
                    Ok((source, None)) => {
                        view.navigation.lesson.source = Some(Arc::new(source));
                        view.status = "Source loaded. Check the procedure against the original message.".into();
                    }
                    Err(_) => {
                        view.navigation.lesson.source = None;
                        view.status = "Could not verify the complete source or project revision. Reopen project lessons and review the source again.".into();
                    }
                }
            });
        }).detach();
        cx.notify();
    }

    fn lesson_source_controls(
        &self,
        review: &Arc<SavedProjectLessons>,
        index: usize,
        id: &str,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_1();
        let bound = review.clone();
        let key = id.to_owned();
        let Some(source) = self
            .navigation
            .lesson
            .source
            .as_ref()
            .filter(|s| s.id == id)
            .cloned()
        else {
            return panel.child(
                Button::new(format!("ordinary.lesson.read.{index}"))
                    .label("Read lesson source")
                    .on_activate(
                        disabled,
                        cx.listener(move |v, _, w, cx| {
                            v.read_lesson_source(bound.clone(), key.clone(), None, w, cx)
                        }),
                    ),
            );
        };
        let fingerprinted = review
            .lessons()
            .iter()
            .any(|row| row["id"] == id && row["sourceMessageSha256"].is_string());
        if !fingerprinted {
            panel = panel.child("This older lesson has no source fingerprint. The current saved text may have changed.");
        }
        panel = panel.child(format!("Saved {} message", source.role)).child(
            div()
                .id(("ordinary.lesson.body", index))
                .max_h(px(210.))
                .overflow_y_scroll()
                .child(source.text.clone()),
        );
        if review.promotable(id) {
            panel = panel.child("A passed check does not confirm this procedure is correct. Creating a draft does not install a skill.")
                .child(Button::new(format!("ordinary.lesson.promote.{index}"))
                    .label("I reviewed the source · Draft user skill")
                    .on_activate(disabled, cx.listener(move |v, _, w, cx| {
                        v.read_lesson_source(bound.clone(), key.clone(), Some(source.clone()), w, cx)
                    })));
        }
        panel.child(
            Button::new(format!("ordinary.lesson.hide.{index}"))
                .label("Hide lesson source")
                .on_activate(
                    disabled,
                    cx.listener(|v, _, _, cx| {
                        if !v.busy() {
                            v.navigation.lesson.source = None;
                            cx.notify();
                        }
                    }),
                ),
        )
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn lesson_skill_keeps_provenance_and_searches_body() {
    let mut row = serde_json::json!({"id":"L","title":"Deploy","text":"Read logs","applicability":"On failure",
        "sourceTaskId":"T","sourceMessageId":"M","revision":"R"});
    assert!(lesson_matches(&row, "read logs") && lesson_matches(&row, "on fail"));
    assert!(!lesson_matches(&row, "source"));
    assert_eq!(
        lesson_seed(&row).unwrap().1,
        "Read logs\n\nApplicability: On failure\nSource: MuseBench lesson L, chat T, message M, revision R"
    );
    row["sourceTaskId"] = serde_json::json!("T\nFake");
    assert!(lesson_seed(&row).is_none());
}
