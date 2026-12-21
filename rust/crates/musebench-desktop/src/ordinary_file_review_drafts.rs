// A window owns these private drafts. They never contain a filesystem handle,
// controller lease, GPUI input entity, or a row number from a previous index.
#[derive(Default)]
pub(super) struct GuideDrafts(Vec<Arc<ParkedNote>>);

#[derive(Default)]
struct RecoveredNotes {
    count: usize,
    obsolete: Vec<Arc<ParkedNote>>,
    show_obsolete: bool,
    page: usize,
}

#[derive(Clone, PartialEq, Eq)]
struct ReviewIdentity {
    directory: (u64, u64),
    baseline: String,
    before: Option<String>,
    after: Option<String>,
    status: String,
}

impl ReviewIdentity {
    fn read(result: &SavedRefreshResult, i: usize) -> Option<Self> {
        let (directory, baseline, before, after) = result.review_note_identity(i)?;
        Some(Self {
            directory,
            baseline: baseline.into(),
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
            status: result.changes.get(i)?.status.clone(),
        })
    }
}

struct ParkedNote {
    owner: Selection,
    revision: String,
    path: String,
    identity: Option<ReviewIdentity>,
    text: String,
}

impl ParkedNote {
    fn matches(&self, owner: &Selection, revision: &str, path: &str, identity: Option<&ReviewIdentity>) -> bool {
        owner.task_id.is_some() && &self.owner == owner
            && !revision.is_empty() && revision == self.revision && path == self.path
            && identity.is_some() && identity == self.identity.as_ref()
    }
}

fn review_paths<'a>(paths: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, Option<usize>> {
    let mut by_path = BTreeMap::new();
    for (i, path) in paths.enumerate() {
        by_path.entry(path).and_modify(|slot| *slot = None).or_insert(Some(i));
    }
    by_path
}

impl GuideDrafts {
    pub(super) fn park(&mut self, b: &ChangeBrowser, result: &SavedRefreshResult, cx: &App) {
        if b.key.capture || b.owner.task_id.is_none() { return; }
        let Some(g) = &b.guide else { return };
        for (&i, field) in &g.notes {
            let value = field.read(cx).value();
            if value.trim().is_empty() { continue; }
            let Some(row) = b.index.files.get(i) else { continue };
            let identity = if result.revision == g.revision &&
                result.changes.get(i).is_some_and(|change| change.path == row.path) {
                ReviewIdentity::read(result, i)
            } else { None };
            self.0.push(Arc::new(ParkedNote {
                owner: b.owner.clone(), revision: g.revision.clone(), path: row.path.clone(),
                identity, text: value.to_string(),
            }));
        }
    }

    pub(super) fn restore(
        &mut self, b: &mut ChangeBrowser, result: &SavedRefreshResult,
        w: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    ) {
        if b.key.capture || b.owner.task_id.is_none() || self.0.is_empty() { return; }
        // Build a transient map from the verified result. A repeated path cannot
        // identify one file, even when one of its versions matches.
        let by_path = review_paths(result.changes.iter().map(|row| row.path.as_str()));
        let mut restored = BTreeMap::new();
        self.0.retain(|draft| {
            if b.owner != draft.owner { return true; }
            let target = by_path.get(draft.path.as_str()).copied().flatten().filter(|&i| {
                !restored.contains_key(&i) && b.index.files.get(i).is_some_and(|row| {
                    draft.matches(&b.owner, &result.revision, &row.path, ReviewIdentity::read(result, i).as_ref())
                })
            });
            if let Some(i) = target {
                restored.insert(i, draft.text.clone());
                return false;
            }
            b.recovered.obsolete.push(draft.clone());
            true
        });
        if restored.is_empty() { return; }
        b.recovered.count = restored.len();
        // A new comparison gets a fresh checklist. Reinstating a note never
        // marks a file reviewed or carries over a prior selection.
        b.guide = Some(LocalGuide {
            revision: result.revision.clone(),
            steps: guided_order(&b.index, &b.matched, &b.reviewed),
            notes: BTreeMap::new(),
            stale: false,
        });
        for (i, text) in restored {
            b.prepare_guide_note(i, w, cx);
            if let Some(field) = b.guide.as_ref().and_then(|g| g.notes.get(&i)) {
                field.update(cx, |input, cx| input.set_value(text, w, cx));
            }
        }
    }
}

const NOTES_COPY_LIMIT: usize = 1024 * 1024;
const PROTECTED_NOTES_LIMIT: usize = 128 * 1024;

struct NotesCopySnapshot {
    owner: Selection,
    text: String,
    pages: Vec<(usize, usize)>,
    current: usize,
    obsolete: usize,
}

struct NotesCopyReview {
    snapshot: Arc<NotesCopySnapshot>,
    page: usize,
}

struct StoredGuidedNotes {
    digest: String,
    text: String,
}

struct CurrentGuidedNotes {
    notes: Vec<(usize, String)>,
    revision: String,
    expected: Option<String>,
    text: String,
}

struct ProtectedNotesReview {
    stored: Option<Arc<StoredGuidedNotes>>,
    candidate: Option<Arc<CurrentGuidedNotes>>,
    deleting: bool,
    page: usize,
}

fn note_pages(text: &str) -> Vec<(usize, usize)> {
    let mut pages = Vec::new();
    let mut start = 0;
    for (offset, _) in text.char_indices() {
        if offset - start >= 2400 {
            pages.push((start, offset));
            start = offset;
        }
    }
    pages.push((start, text.len()));
    pages
}

impl ChangeBrowser {
    fn current_guided_notes(&self, cx: &App) -> Option<Vec<(usize, String)>> {
        let guide = self.guide.as_ref().filter(|guide| !guide.stale)?;
        let mut notes = Vec::new();
        for (&index, field) in &guide.notes {
            let text = field.read(cx).value().to_string();
            if text.trim().is_empty() { continue; }
            if !guide.steps.contains(&index) || self.index.files.get(index)?.unchanged.is_some()
                || text.chars().count() > 500 || text.chars().any(char::is_control) { return None; }
            notes.push((index, text));
            if notes.len() > 128 { return None; }
        }
        (!notes.is_empty()).then_some(notes)
    }

    fn review_protected_candidate(&mut self, source: &SavedRefreshResult, cx: &App) -> bool {
        let Some(notes) = self.current_guided_notes(cx) else { return false; };
        let Some(guide) = &self.guide else { return false; };
        let Some(task) = self.owner.task_id.as_deref() else { return false; };
        let Some(review) = &mut self.protected_notes else { return false; };
        if source.revision != guide.revision { return false; }
        let mut text = format!("Private local guided review · historical copy\nProject: {:?}\nConversation: {:?}\nRevision: {:?}\n", self.owner.project_id,task,guide.revision);
        for (index, note) in &notes {
            let Some(row) = source.changes.get(*index) else { return false; };
            if self.index.files.get(*index).is_none_or(|file| file.path != row.path) { return false; }
            let Some((directory,baseline,before,after)) = source.review_note_identity(*index) else { return false; };
            text.push_str(&format!("\nFile: {:?}\nStatus: {:?}\nDirectory identity: {:?}\nBaseline: {:?}\nBefore SHA-256: {:?}\nAfter SHA-256: {:?}\nComment:\n{}\n",row.path,row.status,directory,baseline,before,after,note));
            if text.len() > PROTECTED_NOTES_LIMIT { return false; }
        }
        review.candidate = Some(Arc::new(CurrentGuidedNotes { notes, revision: guide.revision.clone(),
            expected: review.stored.as_ref().map(|row| row.digest.clone()), text }));
        review.deleting = false;
        review.page = 0;
        self.version = self.version.wrapping_add(1);
        true
    }

    fn protected_notes_controls(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().min_w_0().gap_1();
        if self.key.capture || self.owner.task_id.is_none() { return panel; }
        let Some(review) = &self.protected_notes else {
            return panel.child(change_button(self, "guide.protected.open", "Review protected saved notes…".into(), ChangeAction::ProtectedNotesOpen, busy, cx));
        };
        panel = panel.child(div().id(self.id("guide.protected.heading")).role(Role::Heading).child("Protected local review notes"))
            .child("Saved notes belong to this conversation. Read older notes as historical text. They never mark files reviewed, restore a draft or enter a prompt automatically.")
            .child("A protected save includes up to 128 current comments and a 128 KiB report.");
        let text = if let Some(candidate) = &review.candidate { Some(candidate.text.as_str()) }
            else { review.stored.as_ref().map(|row| row.text.as_str()) };
        if let Some(text) = text {
            let pages = note_pages(text);
            let page = review.page.min(pages.len() - 1);
            let (start, end) = pages[page];
            panel = panel.child(div().id(self.id("guide.protected.preview")).role(Role::Group).max_h(px(200.)).overflow_y_scroll()
                .child(text[start..end].to_owned()))
                .child(div().id(self.id("guide.protected.position")).role(Role::Status).child(format!("Page {} of {}", page + 1, pages.len())))
                .child(div().flex().gap_1()
                    .child(change_button(self, "guide.protected.previous", "Previous page".into(), ChangeAction::ProtectedNotesPage(page.saturating_sub(1)), busy || page == 0, cx))
                    .child(change_button(self, "guide.protected.next", "Next page".into(), ChangeAction::ProtectedNotesPage(page + 1), busy || page + 1 == pages.len(), cx)));
        }
        if let Some(candidate) = &review.candidate {
            panel = panel.child(if candidate.expected.is_some() { "Save these exact current comments and replace the previously reviewed protected copy? Older comments are never reattached automatically." }
                else { "Save these exact current comments as a protected private copy? Obsolete comments remain in the window." })
                .child(change_button(self, "guide.protected.save", "Confirm protected save".into(), ChangeAction::ProtectedNotesSave(candidate.clone()), busy, cx))
                .child(change_button(self, "guide.protected.cancel_save", "Cancel save review".into(), ChangeAction::ProtectedNotesCancel, busy, cx));
        } else if let Some(stored) = &review.stored {
            if review.deleting {
                panel = panel.child("Remove this exact protected saved copy? Current window comments and other conversations are unaffected.")
                    .child(change_button(self, "guide.protected.clear.confirm", "Confirm remove saved notes".into(), ChangeAction::ProtectedNotesClear(stored.clone()), busy, cx))
                    .child(change_button(self, "guide.protected.clear.cancel", "Cancel removal".into(), ChangeAction::ProtectedNotesCancel, busy, cx));
            } else {
                panel = panel.child(change_button(self, "guide.protected.copy", "Copy saved historical notes".into(), ChangeAction::ProtectedNotesCopy(stored.clone()), busy, cx))
                    .child(change_button(self, "guide.protected.clear.review", "Review removal of saved notes".into(), ChangeAction::ProtectedNotesReviewClear, busy, cx));
            }
        } else {
            panel = panel.child("No protected notes are saved for this conversation.");
        }
        if review.candidate.is_none() && !review.deleting && self.current_guided_notes(cx).is_some() {
            panel = panel.child(change_button(self, "guide.protected.review_save", "Review current comments to save…".into(), ChangeAction::ProtectedNotesReviewSave, busy, cx));
        }
        panel.child(change_button(self, "guide.protected.close", "Close protected notes".into(), ChangeAction::ProtectedNotesClose, busy, cx))
    }

    // All rows come from this window and selected chat. Preserve original note
    // text, revision and path, keeping obsolete rows visibly separate. Bound
    // the incremental report before retaining it or writing to a clipboard.
    fn notes_copy_text(&self, cx: &App) -> Option<(String, usize, usize)> {
        if self.key.capture || self.owner.task_id.is_none() { return None; }
        let mut text = format!("Private local guided review\nProject: {:?}\nConversation: {:?}\n",
            self.owner.project_id, self.owner.task_id.as_deref()?);
        let mut current = 0usize;
        let mut obsolete = 0usize;
        if let Some(guide) = &self.guide {
            text.push_str(&format!("\n{} comparison · revision {:?}\n",
                if guide.stale { "Stale" } else { "Reviewed local" }, guide.revision));
            for &index in &guide.steps {
                let row = self.index.files.get(index)?;
                let mark = if self.reviewed.contains(&index) { "x" } else { " " };
                text.push_str(&format!("- [{mark}] {:?}\n", row.path));
                if let Some(note) = guide.notes.get(&index) {
                    let note = note.read(cx).value();
                    if !note.trim().is_empty() {
                        text.push_str(&format!("Comment:\n{}\n", note));
                        current += 1;
                    }
                }
                if text.len() > NOTES_COPY_LIMIT { return None; }
            }
        }
        for note in &self.recovered.obsolete {
            if note.owner != self.owner { return None; }
            text.push_str(&format!("\nObsolete local comment · original revision {:?}\nFile: {:?}\nComment:\n{}\n",
                note.revision, note.path, note.text));
            obsolete += 1;
            if text.len() > NOTES_COPY_LIMIT { return None; }
        }
        (self.guide.is_some() || obsolete > 0).then_some((text, current, obsolete))
    }

    fn open_notes_copy(&mut self, cx: &App) -> bool {
        let Some((text, current, obsolete)) = self.notes_copy_text(cx) else { return false; };
        let pages = note_pages(&text);
        self.notes_copy = Some(NotesCopyReview {
            snapshot: Arc::new(NotesCopySnapshot { owner: self.owner.clone(), text, pages, current, obsolete }),
            page: 0,
        });
        self.version = self.version.wrapping_add(1);
        true
    }

    fn notes_copy_controls(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().min_w_0().gap_1();
        let Some(review) = &self.notes_copy else {
            if self.guide.is_none() && self.recovered.obsolete.is_empty() { return panel; }
            return panel.child(change_button(self, "guide.copy", "Review notes to copy…".into(), ChangeAction::GuideCopy, busy, cx));
        };
        let snapshot = &review.snapshot;
        let page = review.page.min(snapshot.pages.len() - 1);
        let (start, end) = snapshot.pages[page];
        panel = panel.child(div().id(self.id("guide.copy.heading")).role(Role::Heading).child("Review private notes for clipboard"))
            .child(format!("Selected conversation only · {} current or stale comments · {} obsolete comments · {} UTF-8 bytes",
                snapshot.current, snapshot.obsolete, snapshot.text.len()))
            .child("This copies the checklist and exact comment text with their original paths and revisions. Check for private information. No message is sent. The drafts stay in this window.")
            .child(div().id(self.id("guide.copy.preview")).role(Role::Group).max_h(px(200.)).overflow_y_scroll()
                .child(snapshot.text[start..end].to_owned()))
            .child(div().id(self.id("guide.copy.position")).role(Role::Status)
                .child(format!("Page {} of {}", page + 1, snapshot.pages.len())))
            .child(div().flex().flex_wrap().gap_1()
                .child(change_button(self, "guide.copy.previous", "Previous page".into(), ChangeAction::GuideCopyPage(page.saturating_sub(1)), busy || page == 0, cx))
                .child(change_button(self, "guide.copy.next", "Next page".into(), ChangeAction::GuideCopyPage(page + 1), busy || page + 1 >= snapshot.pages.len(), cx))
                .child(change_button(self, "guide.copy.confirm", "Copy reviewed notes".into(), ChangeAction::GuideCopyConfirm(snapshot.clone()), busy, cx))
                .child(change_button(self, "guide.copy.cancel", "Cancel notes copy".into(), ChangeAction::GuideCopyCancel, busy, cx)));
        panel
    }

    fn next_noted_file(&self, cx: &App) -> Option<usize> {
        let g = self.guide.as_ref().filter(|g| !g.stale)?;
        let start = self.selected.and_then(|i| g.steps.iter().position(|&j| j == i)).map_or(0, |p| p + 1);
        g.steps[start..].iter().chain(&g.steps[..start]).copied().find(|i| {
            g.notes.get(i).is_some_and(|field| !field.read(cx).value().trim().is_empty())
        })
    }

    fn obsolete_note_controls(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_1().min_w_0();
        let recovered = &self.recovered;
        let count = recovered.obsolete.len();
        if count == 0 { return panel; }
        let label = if recovered.show_obsolete { "Hide obsolete comments" } else { "Review obsolete comments" };
        panel = panel.child(change_button(self, "guide.obsolete", format!("{label} ({count})"),
            ChangeAction::GuideObsolete, busy, cx));
        if !recovered.show_obsolete { return panel; }
        let i = recovered.page.min(count - 1);
        let draft = &recovered.obsolete[i];
        let label = format!("Obsolete comment {} of {count} · {} · Revision {}", i + 1,
            draft.path.replace(['\r', '\n'], " "), draft.revision.chars().take(12).collect::<String>());
        panel.child("The original comparison no longer matches. This comment stays separate from the current files.")
            .child(label)
            .child(div().id(self.id("guide.obsolete.text")).role(Role::Group)
                .aria_label(draft.text.clone()).child(draft.text.clone()))
            .child(div().flex().flex_wrap().gap_1()
                .child(change_button(self, "guide.obsolete.copy", "Copy obsolete comment".into(),
                    ChangeAction::GuideObsoleteCopy(draft.clone()), busy, cx))
                .child(change_button(self, "guide.older", "Previous comment".into(),
                    ChangeAction::GuideObsoletePage(i.saturating_sub(1)), busy || i == 0, cx))
                .child(change_button(self, "guide.newer", "Next comment".into(),
                    ChangeAction::GuideObsoletePage(i + 1), busy || i + 1 >= count, cx)))
    }
}

impl OrdinaryStartupView {
    fn prepare_protected_notes_save(&mut self, key: ChangeKey, cx: &mut Context<Self>) {
        let Some(source) = self.navigation.refreshed_files.as_ref().filter(|files| files.browser.key == key)
            .map(|files| files.reviewed_source().clone()) else { return; };
        if !self.current_changes_mut(key).is_some_and(|browser| browser.review_protected_candidate(&source, cx)) {
            self.status = "Only up to 128 nonempty comments from the current verified comparison can be saved within the 128 KiB limit.".into();
        }
    }

    fn load_protected_notes(&mut self, key: ChangeKey, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.current_changes_mut(key).map(|browser| browser.owner.clone()) else { return; };
        let Some(task) = owner.task_id.clone() else { return; };
        let project = owner.project_id.clone();
        let profile = self.saved.profile.clone();
        let generation = self.saved.generation.clone();
        self.loading = true;
        self.status = "Reading protected saved notes…".into();
        let job = cx.background_executor().spawn(async move {
            SavedRefreshResult::review_guided_notes(profile, &project, &task, Instant::now()+Duration::from_secs(10))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                if view.saved.generation != generation { return; }
                view.loading = false;
                let Some(browser) = view.current_changes_mut(key).filter(|b| b.owner == owner) else {
                    view.status = "The earlier notes review was closed. Open the current review to read protected notes.".into();
                    cx.notify(); return;
                };
                let stored = match result {
                    Ok(None) => None,
                    Ok(Some((digest,text))) if digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_digit() || matches!(b,b'a'..=b'f'))
                        && !text.is_empty() && text.len() <= PROTECTED_NOTES_LIMIT => Some(Arc::new(StoredGuidedNotes { digest, text })),
                    _ => {
                        browser.protected_notes = None;
                        view.status = "Protected saved notes could not be verified. The saved copy was left untouched.".into();
                        cx.notify();
                        return;
                    }
                };
                browser.protected_notes = Some(ProtectedNotesReview { stored, candidate: None, deleting: false, page: 0 });
                browser.version = browser.version.wrapping_add(1);
                view.status = "Review protected notes for this conversation.".into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn save_protected_notes(&mut self, key: ChangeKey, candidate: Arc<CurrentGuidedNotes>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.navigation.refreshed_files.as_ref().filter(|files| files.browser.key == key)
            .map(|files| files.reviewed_source().clone()) else { return; };
        let Some(browser) = self.current_changes_mut(key) else { return; };
        let current = browser.protected_notes.as_ref().is_some_and(|r| !r.deleting
            && r.candidate.as_ref().is_some_and(|held| Arc::ptr_eq(held, &candidate))
            && r.stored.as_ref().map(|row| row.digest.as_str()) == candidate.expected.as_deref());
        if !current || source.revision != candidate.revision
            || browser.guide.as_ref().is_none_or(|guide| guide.stale || guide.revision != candidate.revision)
            || browser.current_guided_notes(cx).as_ref() != Some(&candidate.notes) {
            self.status = "The current review or comments changed. Review them again before saving.".into();
            cx.notify(); return;
        }
        let owner = browser.owner.clone();
        let generation = self.saved.generation.clone();
        self.loading = true;
        self.navigation.writing = true;
        self.status = "Saving reviewed private comments…".into();
        let job = cx.background_executor().spawn(async move {
            source.save_guided_notes(&candidate.notes,candidate.expected.as_deref(),Instant::now()+Duration::from_secs(10))
        });
        cx.spawn_in(w, async move |this,cx| {
            let result=job.await;
            let _=this.update(cx,|view,cx| {
                if view.saved.generation!=generation { return; }
                view.loading=false;
                view.navigation.writing=false;
                let Some(browser)=view.current_changes_mut(key).filter(|b|b.owner==owner) else{
                    view.status=if result.is_ok(){"Protected comments were saved for the earlier review."}
                        else{"The earlier protected save could not be confirmed. Review saved notes before retrying."}.into();
                    cx.notify();return;
                };
                browser.protected_notes=None;
                browser.version=browser.version.wrapping_add(1);
                view.status=if result.is_ok(){"Protected comments saved. Review saved notes to open the copy."}
                    else{"The protected save could not be confirmed. Review the saved notes before trying again. Window comments remain available."}.into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn clear_protected_notes(&mut self, key: ChangeKey, stored: Arc<StoredGuidedNotes>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.current_changes_mut(key) else { return; };
        if browser.protected_notes.as_ref().is_none_or(|r| r.candidate.is_some() || !r.deleting
            || r.stored.as_ref().is_none_or(|held| !Arc::ptr_eq(held, &stored))) { return; }
        let owner=browser.owner.clone();
        let Some(task)=owner.task_id.clone() else{return;};
        let project=owner.project_id.clone();
        let profile=self.saved.profile.clone();
        let generation=self.saved.generation.clone();
        self.loading=true;
        self.navigation.writing=true;
        self.status="Removing the reviewed protected copy…".into();
        let job=cx.background_executor().spawn(async move {
            SavedRefreshResult::clear_guided_notes(profile,&project,&task,&stored.digest,Instant::now()+Duration::from_secs(10))
        });
        cx.spawn_in(w,async move|this,cx| {
            let result=job.await;
            let _=this.update(cx,|view,cx| {
                if view.saved.generation!=generation{return;}
                view.loading=false;
                view.navigation.writing=false;
                let Some(browser)=view.current_changes_mut(key).filter(|b|b.owner==owner) else{
                    view.status=if result.is_ok(){"The earlier protected notes were removed."}
                        else{"The earlier removal could not be confirmed. Review saved notes before retrying."}.into();
                    cx.notify();return;
                };
                browser.protected_notes=None;
                browser.version=browser.version.wrapping_add(1);
                view.status=if result.is_ok(){"The reviewed protected notes were removed. Window comments remain available."}
                    else{"Removal could not be confirmed. Review the saved notes before trying again."}.into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod guided_draft_tests {
    use super::*;

    fn draft() -> ParkedNote {
        ParkedNote {
            owner: Selection { project_id: "project".into(), task_id: Some("chat".into()) },
            revision: "revision".into(),
            path: "src/a.rs".into(),
            identity: Some(ReviewIdentity {
                directory: (3, 6), baseline: "base".into(), before: Some("old".into()),
                after: Some("new".into()), status: "modified".into(),
            }),
            text: "Review this line".into(),
        }
    }

    #[::core::prelude::v1::test]
    fn guided_draft_matches_only_the_original_chat_revision_and_path() {
        let note = draft();
        let identity = note.identity.as_ref();
        assert!(note.matches(&note.owner, "revision", "src/a.rs", identity));
        assert!(!note.matches(&note.owner, "other", "src/a.rs", identity));
        assert!(!note.matches(&note.owner, "revision", "src/A.rs", identity));
        assert!(!note.matches(&note.owner, "revision", "moved/a.rs", identity));
        assert!(!note.matches(&note.owner, "revision", "src/a.rs", None));
        for other in [
            Selection { project_id: "other".into(), task_id: Some("chat".into()) },
            Selection { project_id: "project".into(), task_id: Some("other".into()) },
            Selection { project_id: "project".into(), task_id: None },
        ] {
            assert!(!note.matches(&other, "revision", "src/a.rs", identity));
        }
    }

    #[::core::prelude::v1::test]
    fn guided_draft_rejects_replaced_checkout_changed_baseline_or_changed_file() {
        let note = draft();
        let original = note.identity.as_ref().unwrap();
        for other in [
            ReviewIdentity { directory: (3, 7), ..original.clone() },
            ReviewIdentity { baseline: "another".into(), ..original.clone() },
            ReviewIdentity { before: None, ..original.clone() },
            ReviewIdentity { after: Some("replacement".into()), ..original.clone() },
            ReviewIdentity { status: "added".into(), ..original.clone() },
        ] {
            assert!(!note.matches(&note.owner, &note.revision, &note.path, Some(&other)));
        }
    }

    #[::core::prelude::v1::test]
    fn guided_draft_resolves_new_index_and_rejects_missing_or_duplicate_entries() {
        let rows = review_paths(["b", "a", "c", "c"].into_iter());
        assert_eq!(rows.get("a"), Some(&Some(1)));
        assert_eq!(rows.get("b"), Some(&Some(0)));
        assert_eq!(rows.get("c"), Some(&None));
        assert!(!rows.contains_key("removed"));
    }
}
