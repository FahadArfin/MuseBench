//! Permanent deletion is separate from reversible archive/restore. The platform
//! binds the review to the searched row and rechecks its dependents at commit.
use super::*;
use musebench_platform::ordinary_profile::ArchivedChatRemovalReview;
#[cfg(feature = "standalone")]
use musebench_platform::ordinary_profile::UnarchivedChatRemovalReview;

pub(super) enum SealedReview {
    Archived(ArchivedChatRemovalReview),
    #[cfg(feature = "standalone")]
    Unarchived(UnarchivedChatRemovalReview),
}

impl SealedReview {
    fn summary(&self) -> &str {
        match self {
            Self::Archived(review) => review.summary(),
            #[cfg(feature = "standalone")]
            Self::Unarchived(review) => review.summary(),
        }
    }

    fn confirm(self, deadline: Instant) -> std::result::Result<(), String> {
        match self {
            Self::Archived(review) => review.confirm(deadline),
            #[cfg(feature = "standalone")]
            Self::Unarchived(review) => review.confirm(deadline),
        }
    }
}

pub(super) enum Removal {
    Preparing,
    Review(Box<SealedReview>),
    Deleting,
}

fn detail(id: &'static str, value: String) -> Stateful<Div> {
    // A saved name must not be able to inject line breaks or reorder the warning.
    let text: String = value.chars().map(|c| {
        if c.is_control() || matches!(c, '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            ' '
        } else {
            c
        }
    }).collect();
    div().id(id).role(Role::Label).aria_value(text.clone()).child(text)
}

impl OrdinaryStartupView {
    fn deletion_blocker(&self, row: &Row) -> Option<&'static str> {
        if !row.archived && !cfg!(feature = "standalone") {
            return Some("Archive this chat before reviewing permanent deletion.");
        }
        if row.pinned {
            return Some("Unpin this chat and search again before reviewing permanent deletion.");
        }
        if [&self.selected, &self.saved.sidebar.active].into_iter().any(|owner| {
            owner.as_ref().and_then(|s| s.task_id.as_deref()) == Some(row.id.as_str())
        }) {
            return Some("Switch away from this chat before deleting it.");
        }
        if row.deletion_revision.as_deref().is_none_or(str::is_empty) {
            return Some("To review permanent deletion, search for this chat again when all work is idle.");
        }
        if self.closing || self.section != Section::Code || !self.chat_library.visible
            || self.busy() || self.local_cli.preview_blocked() || !self.navigation_owners().is_empty()
            || self.navigation.reviewing_navigation() || self.schedule_runtime.present()
        {
            return Some("Finish active chats, schedules and pending workspace changes before deleting a chat.");
        }
        None
    }

    pub(super) fn chat_removal_options(&self, panel: Div, row: &Row, cx: &mut Context<Self>) -> Div {
        let generation = self.chat_library.generation;
        if let Some(reason) = self.deletion_blocker(row) {
            return panel.child(detail("ordinary.task.delete.unavailable", reason.into()));
        }
        let (id, label) = if row.archived {
            ("ordinary.task.delete.review", "Review permanent deletion…")
        } else {
            ("ordinary.task.unarchived-delete.review", "Review permanent deletion without archiving…")
        };
        panel.child(Button::new(id).label(label)
            .on_activate(false, cx.listener(move |this, _, w, cx| {
                this.prepare_chat_removal(generation, w, cx);
            })))
    }

    fn prepare_chat_removal(&mut self, generation: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat_library.generation != generation || self.chat_library.removal.is_some() {
            return;
        }
        let Some(row) = self.chat_library.selected.clone() else { return };
        if self.deletion_blocker(&row).is_some() { return; }
        let Some(revision) = row.deletion_revision else { return };
        let profile = self.saved.profile.clone();
        self.chat_library.reset_review();
        let serial = self.chat_library.generation;
        self.chat_library.removal = Some(Removal::Preparing);
        let job = cx.background_executor().spawn(async move {
            #[cfg(feature = "standalone")]
            if !row.archived {
                return UnarchivedChatRemovalReview::prepare(profile, &row.project_id, &row.id,
                    &row.project_name, &row.title, &row.updated_at, &revision,
                    Instant::now() + Duration::from_secs(10)).map(SealedReview::Unarchived);
            }
            ArchivedChatRemovalReview::prepare(profile, &row.project_id, &row.id, &row.project_name,
                &row.title, &row.updated_at, &revision, Instant::now() + Duration::from_secs(10))
                .map(SealedReview::Archived)
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |this, _, cx| {
                let state = &mut this.chat_library;
                if state.generation != serial || !matches!(state.removal, Some(Removal::Preparing)) {
                    return;
                }
                state.reset_review();
                if state.visible && this.section == Section::Code && !this.closing {
                    match result {
                        Ok(review) => state.removal = Some(Removal::Review(Box::new(review))),
                        Err(reason) => {
                            // Keep reversible actions available. A retry requires a fresh search.
                            state.matches = None;
                            if let Some(row) = state.selected.as_mut() { row.deletion_revision = None; }
                            state.notice = reason;
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn confirm_chat_removal(&mut self, generation: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat_library.generation != generation
            || !matches!(self.chat_library.removal, Some(Removal::Review(_)))
            || self.chat_library.selected.as_ref().is_none_or(|row| self.deletion_blocker(row).is_some())
        {
            return;
        }
        let Some(row) = self.chat_library.selected.as_ref() else { return };
        let archived = row.archived;
        let task = row.id.clone();
        let Some(Removal::Review(review)) = self.chat_library.removal.take() else { return };
        if matches!(review.as_ref(), SealedReview::Archived(_)) != archived { return; }
        let profile = self.saved.profile.clone();
        self.chat_library.reset_review();
        let serial = self.chat_library.generation;
        self.chat_library.removal = Some(Removal::Deleting);
        let job = cx.background_executor().spawn(async move {
            (*review).confirm(Instant::now() + Duration::from_secs(15))?;
            let sidebar = if archived { None } else {
                OrdinaryWorker::read_bootstrap_sidebar(profile, Instant::now() + READ_BUDGET)
                    .ok().flatten().and_then(|v| serde_json::from_value::<Sidebar>(v).ok())
            };
            Ok::<_, String>(sidebar)
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |this, w, cx| {
                let state = &mut this.chat_library;
                if state.generation != serial || !matches!(state.removal, Some(Removal::Deleting)) {
                    return;
                }
                state.reset_review();
                state.selected = None;
                state.matches = None;
                match result {
                    Ok(sidebar) => {
                        this.notices.refresh_activity();
                        this.status = if archived {
                            "Archived chat permanently deleted from this workspace."
                        } else if let Some(fresh) = sidebar.filter(|s| s.active == this.saved.sidebar.active
                            && s.active_project_root == this.saved.sidebar.active_project_root
                            && !s.tasks.iter().any(|t| t.id == task)) {
                            this.saved.sidebar = fresh;
                            this.page_changed = false;
                            "Chat permanently deleted without archiving."
                        } else {
                            // Removal is already verified. Never install another selection
                            // if the separate sidebar refresh raced a workspace change.
                            this.saved.sidebar.tasks.retain(|t| t.id != task);
                            this.saved.sidebar.collections = Default::default();
                            this.page_changed = true;
                            "Chat permanently deleted. Refresh the workspace to update the chat list."
                        }.into();
                        state.notice = this.status.clone();
                        if this.section == Section::Code && state.visible && !this.closing {
                            this.search_project_chats(w, cx);
                        }
                    }
                    Err(reason) => {
                        this.status = reason.clone();
                        state.notice = reason;
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn removal_panel(&self, panel: Div, stage: &Removal, cx: &mut Context<Self>) -> Div {
        let Some(row) = &self.chat_library.selected else { return panel };
        let generation = self.chat_library.generation;
        let kind = if row.archived { "Archived chat" } else { "Unarchived chat" };
        let mut panel = panel
            .child(detail("ordinary.task.delete.project", format!("Project · {}", row.project_name)))
            .child(detail("ordinary.task.delete.title", format!("{kind} · {}", row.title)))
            .child(detail("ordinary.task.delete.updated", format!("Last updated · {}", row.updated_at)))
            .child(detail("ordinary.task.delete.id", format!("Chat ID · {}", row.id)));
        let Removal::Review(review) = stage else {
            let message = if matches!(stage, Removal::Preparing) {
                "Checking this chat and its saved history…"
            } else {
                "Deleting the reviewed chat…"
            };
            return panel.child(div().id("ordinary.task.delete.status").role(Role::Status)
                .aria_label(message).child(message));
        };
        let (confirm_id, confirm_label) = if row.archived {
            ("ordinary.task.delete.confirm", "Delete permanently")
        } else {
            panel = panel.child(detail("ordinary.task.unarchived-delete.warning",
                "This chat is still in your chat list. Deleting now skips the archive. To keep it for later, cancel and choose Archive chat.".into()));
            ("ordinary.task.unarchived-delete.confirm", "Delete permanently without archiving")
        };
        panel = panel
            .child(detail("ordinary.task.delete.summary", review.summary().to_owned()))
            .child(detail("ordinary.task.delete.warning",
                "This permanently deletes this local chat, its history, drafts and related records. You cannot undo this. The project, its files and external chat history stay unchanged.".into()));
        let blocked = self.deletion_blocker(row);
        if let Some(reason) = blocked {
            panel = panel.child(detail("ordinary.task.delete.blocked", reason.into()));
        }
        panel.child(div().flex().flex_wrap().gap_2()
            .child(Button::new("ordinary.task.delete.cancel").label("Cancel")
                .on_activate(false, cx.listener(move |this, _, _, cx| {
                    if this.chat_library.generation == generation
                        && matches!(this.chat_library.removal, Some(Removal::Review(_)))
                    {
                        this.chat_library.reset_review();
                        cx.notify();
                    }
                })))
            .child(Button::new(confirm_id).label(confirm_label)
                .on_activate(blocked.is_some(), cx.listener(move |this, _, w, cx| {
                    this.confirm_chat_removal(generation, w, cx);
                }))))
    }
}
