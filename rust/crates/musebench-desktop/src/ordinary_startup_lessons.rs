use musebench_platform::ordinary_profile::{
    SavedLessonDecision, SavedLessonMessage, SavedProjectLessons,
};

include!("ordinary_lesson_source.rs");

#[derive(Default)]
struct LessonsView {
    selection: Option<Selection>,
    source: Option<Arc<LessonSource>>,
    review: Option<Arc<SavedProjectLessons>>,
    message: Option<Arc<SavedLessonMessage>>,
    picker: Option<LessonSourcePage>,
    source_query: Option<Entity<InputState>>,
    _source_query_subscription: Option<Subscription>,
}

fn lesson_page_cursor(value: &serde_json::Value, previous: Option<&str>) -> Result<Option<String>, ()> {
    match value {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(id) if !id.is_empty() && id.len() <= 800 && Some(id.as_str()) != previous => Ok(Some(id.clone())),
        _ => Err(()),
    }
}

fn lesson_source_matches(filter: Option<&musebench_core::history_find::LiteralQuery>, text: &str) -> bool {
    !text.trim().is_empty() && filter.is_none_or(|query| query.contains(text))
}

// One independent bounded page; paging never changes the visible chat history.
struct LessonSourcePage {
    rows: Vec<(String, String)>,
    before: Option<String>,
    query: String,
}

impl OrdinaryStartupView {
    pub(super) fn editing_project_lesson(&self, cx: &App) -> bool {
        self.navigation.lesson.message.is_some()
            && [
                &self.navigation.lesson_title,
                &self.navigation.lesson_text,
                &self.navigation.lesson_scope,
            ]
            .iter()
            .any(|v| !v.read(cx).value().is_empty())
    }
    pub(super) fn lesson_allows_navigation(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let editing = self.navigation.lesson.message.is_some()
            && [
                &self.navigation.lesson_title,
                &self.navigation.lesson_text,
                &self.navigation.lesson_scope,
            ]
            .iter()
            .any(|i| i.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()));
        if editing || self.editing_project_lesson(cx) {
            self.section = Section::Code;
            self.status = "Propose or discard the lesson before leaving this chat.".into();
            cx.notify();
            return false;
        }
        true
    }
    fn clear_lesson(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.navigation.lesson = Default::default();
        self.navigation.lesson_search.update(cx, |s, cx| s.set_value("", w, cx));
        for input in [
            &self.navigation.lesson_title,
            &self.navigation.lesson_text,
            &self.navigation.lesson_scope,
        ] {
            input.update(cx, |s, cx| s.set_value("", w, cx));
        }
    }
    pub(super) fn open_lesson_review(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self
            .selected
            .clone()
            .filter(|o| Some(o) == self.saved.sidebar.active.as_ref())
        else {
            return;
        };
        if self.busy() || !self.allow_native_navigation(w, cx) {
            return;
        }
        self.clear_lesson(w, cx);
        let source_query = cx.new(|cx| InputState::new(w, cx).placeholder("Search saved source messages")
            .validate(|s, _| s.encode_utf16().count() <= 200));
        let source_query_subscription = cx.subscribe_in(&source_query, w, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        self.loading = true;
        let pr = self.saved.profile.clone();
        let expected_profile = pr.clone();
        let target = owner.clone();
        let job = cx.background_executor().spawn(async move {
            let d = Instant::now() + Duration::from_secs(20);
            let review =
                SavedProjectLessons::inspect(pr, &target.project_id, target.task_id.as_deref(), d)?;
            let message = id
                .as_deref()
                .map(|id| review.message(id, d).map(Arc::new))
                .transpose()?;
            Ok::<_, ColdComposerError>((Arc::new(review), message))
        });
        cx.spawn_in(w,async move|this,cx|{let result=job.await;let _=this.update(cx,|view,cx|{
            view.loading=false;if !view.closing && Arc::ptr_eq(&expected_profile, &view.saved.profile)
                && view.selected.as_ref()==Some(&owner)&&view.saved.sidebar.active.as_ref()==Some(&owner){
                match result{Ok((review,message))=>{view.navigation.lesson=LessonsView{selection:Some(owner),review:Some(review),message,source:None,picker:None,source_query:Some(source_query),_source_query_subscription:Some(source_query_subscription)};},
                    Err(_)=>view.status="The selected project or complete source message is unavailable for lesson review.".into()}
            }cx.notify();
        });}).detach();
        cx.notify();
    }
    fn page_lesson_sources(&mut self, owner: &Selection, cursor: Option<String>,
        review: &Arc<SavedProjectLessons>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.chat_selection_busy()
            || self.selected.as_ref() != Some(owner)
            || self.saved.sidebar.active.as_ref() != Some(owner)
            || self.navigation.lesson.selection.as_ref() != Some(owner)
            || self.navigation.lesson.message.is_some()
            || !self.navigation.lesson.review.as_ref().is_some_and(|current| Arc::ptr_eq(current, review))
            || cursor.as_ref().is_some_and(|id| self.navigation.lesson.picker.as_ref()
                .and_then(|page| page.before.as_ref()) != Some(id))
        { return; }
        let Some(task) = owner.task_id.clone() else { return };
        let Some(query) = self.navigation.lesson.source_query.as_ref()
            .map(|field| field.read(cx).value().trim().to_owned()) else { return };
        if query.encode_utf16().count() > 200 || cursor.is_some() && self.navigation.lesson.picker.as_ref()
            .is_none_or(|page| page.query != query) { return; }
        let expected_query = query.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let expected_owner = owner.clone();
        let expected_review = review.clone();
        let reader_review = review.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(20);
            let raw = OrdinaryWorker::read_bootstrap_history(profile, &task, cursor.as_deref(), deadline)
                .map_err(|_| ())?.ok_or(())?;
            let values = raw["messages"].as_array().filter(|v| v.len() <= 20).ok_or(())?;
            let before = lesson_page_cursor(&raw["before"], cursor.as_deref())?;
            let filter = if query.is_empty() { None } else {
                Some(musebench_core::history_find::LiteralQuery::new(&query).ok_or(())?)
            };
            let mut rows = Vec::new();
            for value in values {
                let id = value["id"].as_str().filter(|id| !id.is_empty() && id.len() <= 800).ok_or(())?;
                if rows.iter().any(|(existing, _): &(String, String)| existing == id) { return Err(()); }
                match reader_review.message(id, deadline) {
                    Ok(message) if lesson_source_matches(filter.as_ref(), message.text()) => {
                        let label = format!("Use {} message · {}", message.role(), message.text().chars().take(65).collect::<String>());
                        rows.push((id.to_owned(), label));
                    }
                    Ok(_) | Err(ColdComposerError::Unsupported) => {}
                    Err(_) => return Err(()),
                }
            }
            Ok::<_, ()>(LessonSourcePage { rows, before, query })
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                if !view.closing && Arc::ptr_eq(&expected_profile, &view.saved.profile)
                    && view.selected.as_ref() == Some(&expected_owner)
                    && view.saved.sidebar.active.as_ref() == Some(&expected_owner)
                    && view.navigation.lesson.selection.as_ref() == Some(&expected_owner)
                    && view.navigation.lesson.review.as_ref().is_some_and(|r| Arc::ptr_eq(r, &expected_review))
                    && view.navigation.lesson.message.is_none()
                    && view.navigation.lesson.source_query.as_ref().is_some_and(|field|
                        field.read(cx).value().trim() == expected_query) {
                    match result {
                        Ok(page) => { view.navigation.lesson.picker = Some(page); view.status = "Saved lesson source page loaded. Choose a message to review.".into(); }
                        Err(()) => { view.status = "The source page changed or could not be verified. Reopen lessons to review the current chat.".into(); }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn choose_paged_lesson_source(&mut self, owner: &Selection, review: &Arc<SavedProjectLessons>,
        id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.selected.as_ref() != Some(owner) || self.saved.sidebar.active.as_ref() != Some(owner)
            || self.navigation.lesson.selection.as_ref() != Some(owner)
            || !self.navigation.lesson.review.as_ref().is_some_and(|r| Arc::ptr_eq(r, review))
            || !self.navigation.lesson.picker.as_ref().is_some_and(|page|
                self.navigation.lesson.source_query.as_ref().is_some_and(|field| field.read(cx).value().trim() == page.query)
                && page.rows.iter().any(|(row, _)| row == id))
        { return; }
        self.open_lesson_review(Some(id.to_owned()), w, cx);
    }
    fn save_lesson(
        &mut self,
        choice: Option<(String, SavedLessonDecision)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || choice.is_none()
                && [
                    &self.navigation.lesson_title,
                    &self.navigation.lesson_text,
                    &self.navigation.lesson_scope,
                ]
                .iter()
                .any(|i| i.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()))
        {
            return;
        }
        let Some(owner) = self.selected.clone().filter(|o| {
            Some(o) == self.navigation.lesson.selection.as_ref()
                && Some(o) == self.saved.sidebar.active.as_ref()
        }) else {
            return;
        };
        let Some(review) = self.navigation.lesson.review.clone() else {
            return;
        };
        let expected_review = review.clone();
        let expected_profile = self.saved.profile.clone();
        let message = self.navigation.lesson.message.clone();
        let read = |v: &Entity<InputState>| v.read(cx).value().to_string();
        let title = read(&self.navigation.lesson_title);
        let text = read(&self.navigation.lesson_text);
        let scope = read(&self.navigation.lesson_scope);
        self.loading = true;
        self.navigation.writing = true;
        let job = cx.background_executor().spawn(async move {
            let d = Instant::now() + Duration::from_secs(20);
            match choice {
                Some((id, decision)) => review.decide(&id, decision, d),
                None => review
                    .propose(
                        message.as_deref().ok_or(ColdComposerError::Stale)?,
                        &title,
                        &text,
                        &scope,
                        d,
                    )
                    .map(|_| ()),
            }
        });
        cx.spawn_in(w,async move|this,cx|{let result=job.await;let _=this.update_in(cx,|view,w,cx|{
            view.loading=false;view.navigation.writing=false;
            let same_owner = view.selected.as_ref()==Some(&owner)
                && view.saved.sidebar.active.as_ref()==Some(&owner)
                && Arc::ptr_eq(&expected_profile, &view.saved.profile);
            if same_owner && matches!(&result, Err(ColdComposerError::Unknown)) {
                // Uncertain publication must fence this owner even if its review was replaced.
                view.navigation.unknown=true;
                view.status="The lesson result is unconfirmed. Reopen the project to review it.".into();
            } else if !view.closing && same_owner && view.navigation.lesson.review.as_ref().is_some_and(|current| Arc::ptr_eq(current, &expected_review)) {match result{
                Ok(())=>{view.clear_lesson(w,cx);view.open_lesson_review(None,w,cx);view.status="Project lesson saved.".into();}
                Err(_)=>view.status="The source, instructions, or lesson status changed, or the proposal duplicates an existing lesson. Review the current project again.".into(),
            }}cx.notify();
        });}).detach();
        cx.notify();
    }
    pub(super) fn project_lesson_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut box_ = div().flex().flex_col().gap_2();
        let Some(active) = self
            .selected
            .as_ref()
            .filter(|o| Some(*o) == self.saved.sidebar.active.as_ref())
        else {
            return box_;
        };
        let Some(review) = self
            .navigation
            .lesson
            .review
            .as_ref()
            .filter(|_| self.navigation.lesson.selection.as_ref() == Some(active))
        else {
            return box_.child(
                Button::new("ordinary.saved.lessons.open")
                    .label("Project lessons…")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| v.open_lesson_review(None, w, cx)),
                    ),
            );
        };
        if let Some(m) = &self.navigation.lesson.message {
            box_ = box_
                .child(format!("Source message · {} · {}", m.role(), m.id()))
                .child(m.text().to_owned())
                .child(format!("Source revision {}", m.revision()));
            let metadata = m.metadata();
            for key in ["annotations", "images", "files", "sources"] {
                if let Some(items) = metadata[key].as_array().filter(|s| !s.is_empty()) {
                    box_ = box_.child(format!(
                        "{key} · {}",
                        serde_json::Value::Array(items.clone())
                    ));
                }
            }
            box_ = box_
                .child(Input::new(&self.navigation.lesson_title).aria_label("Lesson title"))
                .child(Input::new(&self.navigation.lesson_text).aria_label("Lesson text"))
                .child(
                    Input::new(&self.navigation.lesson_scope)
                        .aria_label("When this lesson applies"),
                );
            let empty = [
                &self.navigation.lesson_title,
                &self.navigation.lesson_text,
                &self.navigation.lesson_scope,
            ]
            .iter()
            .any(|s| s.read(cx).value().trim().is_empty());
            box_ = box_.child(
                Button::new("ordinary.saved.lessons.propose")
                    .label("Save proposed lesson")
                    .on_activate(
                        disabled || empty,
                        cx.listener(|v, _, w, cx| v.save_lesson(None, w, cx)),
                    ),
            );
        } else {
            if review.lessons().is_empty() {
                box_ = box_.child("This project has no saved lessons.");
            }
            if !review.instructions().is_empty() {
                box_ = box_
                    .child("Current project instructions")
                    .child(review.instructions().to_owned());
            }
            let query = self.navigation.lesson_search.read(cx).value().trim().to_lowercase();
            if !review.lessons().is_empty() {
                box_ = box_.child(Input::new(&self.navigation.lesson_search).aria_label("Search lessons"));
                if !review.lessons().iter().any(|row| lesson_matches(row, &query)) {
                    box_ = box_.child("No matching project lessons.");
                }
            }
            for (index, row) in review.lessons().iter().enumerate() {
                if !lesson_matches(row, &query) { continue; }
                let Some(id) = row["id"].as_str() else {
                    continue;
                };
                let status = row["status"].as_str().unwrap_or_default();
                box_ = box_
                    .child(format!(
                        "{} · {status}",
                        row["title"].as_str().unwrap_or_default()
                    ))
                    .child(row["text"].as_str().unwrap_or_default().to_owned())
                    .child(format!(
                        "Applies to {}",
                        row["applicability"].as_str().unwrap_or_default()
                    ));
                if let (Some(task), Some(message), Some(revision)) = (
                    row["sourceTaskId"].as_str(),
                    row["sourceMessageId"].as_str(),
                    row["revision"].as_str(),
                ) {
                    box_ = box_.child(format!(
                        "Source chat {task} · message {message} · revision {revision}"
                    ));
                }
                box_ = box_.child(self.lesson_source_controls(review, index, id, disabled, cx));
                if row["validation"]["status"] == "passed" && row["revision"].is_string()
                    && row["validation"]["revision"] == row["revision"] {
                    let script = row["validation"]["script"].as_str().unwrap_or("Project check");
                    box_ = box_.child(format!("Passed on the source revision · {script}"));
                } else {
                    box_ = box_.child("No matching passing check for this revision.");
                }
                if status == "proposed" {
                    box_ = box_.child("Proposed addition to project instructions").child(format!(
                        "<!-- MuseBench lesson {id} -->\n{} ({})\n{}\n<!-- End MuseBench lesson {id} -->",
                        row["title"].as_str().unwrap_or_default(), row["applicability"].as_str().unwrap_or_default(),
                        row["text"].as_str().unwrap_or_default()
                    ));
                }
                if status == "proposed" || status == "accepted" {
                    for (label, action) in if status == "accepted" {
                        vec![("Remove from instructions", SavedLessonDecision::Revoke)]
                    } else {
                        vec![
                            ("Add to instructions", SavedLessonDecision::Accept),
                            ("Reject proposal", SavedLessonDecision::Reject),
                        ]
                    } {
                        let k = id.to_owned();
                        box_ = box_.child(
                            Button::new(format!("ordinary.saved.lesson.{index}.{label}"))
                                .label(label)
                                .on_activate(
                                    disabled,
                                    cx.listener(move |v, _, w, cx| {
                                        v.save_lesson(Some((k.clone(), action)), w, cx)
                                    }),
                                ),
                        );
                    }
                }
            }
            if active.task_id.is_some() {
                let owner = active.clone();
                let expected_review = review.clone();
                if let Some(query) = &self.navigation.lesson.source_query {
                    box_ = box_.child(Input::new(query).aria_label("Search saved lesson source messages").disabled(disabled));
                }
                box_ = box_.child("Search complete saved messages, one page at a time. Leave the search empty to browse. Paging does not select a source or move the chat.")
                    .child(Button::new("ordinary.saved.lesson.sources.latest").label("Search latest lesson sources")
                        .on_activate(disabled, cx.listener(move |v, _, w, cx|
                            v.page_lesson_sources(&owner, None, &expected_review, w, cx))));
                if let Some(page) = self.navigation.lesson.picker.as_ref().filter(|page|
                    self.navigation.lesson.source_query.as_ref().is_some_and(|field| field.read(cx).value().trim() == page.query)) {
                    if page.rows.is_empty() { box_ = box_.child("No matching complete messages on this page. Search older sources if available."); }
                    for (index, (id, label)) in page.rows.iter().enumerate() {
                        let owner = active.clone();
                        let expected_review = review.clone();
                        let id = id.clone();
                        box_ = box_.child(Button::new(("ordinary.saved.lesson.page.source", index)).label(label.clone())
                            .on_activate(disabled, cx.listener(move |v, _, w, cx|
                                v.choose_paged_lesson_source(&owner, &expected_review, &id, w, cx))));
                    }
                    if let Some(cursor) = &page.before {
                        let owner = active.clone();
                        let expected_review = review.clone();
                        let cursor = cursor.clone();
                        box_ = box_.child(Button::new("ordinary.saved.lesson.sources.older").label("Search older lesson sources")
                            .on_activate(disabled, cx.listener(move |v, _, w, cx|
                                v.page_lesson_sources(&owner, Some(cursor.clone()), &expected_review, w, cx))));
                    }
                }
            }
            for (i, message) in self
                .messages
                .iter()
                .enumerate()
                .filter(|(_, m)| !m.text.trim().is_empty())
            {
                let id = message.id.clone();
                let label = format!(
                    "Use {} message · {}",
                    message.role,
                    message.text.chars().take(65).collect::<String>()
                );
                box_ = box_.child(
                    Button::new(format!("ordinary.saved.lesson.source.{i}"))
                        .label(label)
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, w, cx| {
                                v.open_lesson_review(Some(id.clone()), w, cx)
                            }),
                        ),
                );
            }
        }
        let label = if self.editing_project_lesson(cx) {
            "Discard lesson draft"
        } else {
            "Close lessons"
        };
        box_.child(
            Button::new("ordinary.saved.lessons.close")
                .label(label)
                .on_activate(
                    disabled,
                    cx.listener(|v, _, w, cx| {
                        v.clear_lesson(w, cx);
                        cx.notify();
                    }),
                ),
        )
    }
}

#[cfg(test)]
mod lesson_source_paging_tests {
    use super::{lesson_page_cursor, lesson_source_matches};
    #[::core::prelude::v1::test]
    fn lesson_filter_matches_full_text_and_empty_query_browses() {
        let filter = musebench_core::history_find::LiteralQuery::new("target").unwrap();
        assert!(lesson_source_matches(None, "Unfiltered"));
        assert!(lesson_source_matches(Some(&filter), "Earlier message with TARGET at the end"));
        assert!(!lesson_source_matches(Some(&filter), "Different source"));
    }
    #[::core::prelude::v1::test]
    fn cursor_is_bounded_and_must_advance() {
        assert_eq!(lesson_page_cursor(&serde_json::Value::Null, Some("old")), Ok(None));
        assert_eq!(lesson_page_cursor(&serde_json::json!("next"), Some("old")), Ok(Some("next".into())));
        assert!(lesson_page_cursor(&serde_json::json!("old"), Some("old")).is_err());
        assert!(lesson_page_cursor(&serde_json::json!(""), None).is_err());
        assert!(lesson_page_cursor(&serde_json::json!("x".repeat(801)), None).is_err());
    }
}
