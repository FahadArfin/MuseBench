use super::*;
use gpui_kit::component::{input::Input};
use musebench_platform::ordinary_profile::{OrdinarySavedRelations, SavedRelationAction};

#[derive(Default)]
pub(super) struct LinkedChat {
    review: Option<Arc<OrdinarySavedRelations>>,
    profile: Option<Arc<OrdinaryProfile>>,
    choice: Option<SavedRelationAction>,
    page: usize,
    detail: usize,
    confirming: bool,
    from_hub: bool,
}
impl LinkedChat {
    pub(super) fn from_hub(&self) -> bool { self.from_hub && self.review.is_some() }
    pub(in crate::ordinary_startup_view) fn is_open(&self) -> bool { self.review.is_some() }
}
// A queued paging or close activation must still target the same review and
// displayed state, even if another linked-chat review replaced it meanwhile.
fn linked_control_current(same_review: bool, rendered: usize, current: usize) -> bool {
    same_review && rendered == current
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn linked_control_rejects_replaced_review_or_changed_page() {
    assert!(linked_control_current(true, 2, 2));
    assert!(!linked_control_current(false, 2, 2));
    assert!(!linked_control_current(true, 2, 3));
}

impl OrdinaryStartupView {
    fn linked_review_current(&self, review: &Arc<OrdinarySavedRelations>) -> bool {
        let active = self.saved.sidebar.active.as_ref();
        self.section == Section::Code && !self.closing && !self.opening
            && self.selected.as_ref() == active
            && self.navigation.linked.profile.as_ref().is_some_and(|p| Arc::ptr_eq(p, &self.saved.profile))
            && self.navigation.linked.review.as_ref().is_some_and(|r| Arc::ptr_eq(r, review))
            && review.matches_active(active.map(|s| s.project_id.as_str()), active.and_then(|s| s.task_id.as_deref()))
    }
    pub(super) fn side_draft_pending(&self, cx: &App) -> bool {
        self.navigation.linked.review.is_some()
            && !self.navigation.linked.confirming
            && !self.navigation.side_text.read(cx).value().is_empty()
    }
    pub(super) fn load_related_chats(
        &mut self,
        source: Option<chat_library::Row>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load_related_chats_target(source,None,None,None,w,cx);
    }
    pub(super) fn load_related_chats_from_reply(&mut self,reply:reply_actions::ReplyTarget,w:&mut Window,cx:&mut Context<Self>){
        self.load_related_chats_target(None,Some(reply),None,None,w,cx);
    }
    pub(super) fn review_project_side_chat(&mut self, row: chat_library::Row, text: String, w: &mut Window, cx: &mut Context<Self>) {
        self.load_related_chats_target(Some(row), None, Some(SavedRelationAction::Side { text }), None, w, cx);
    }
    pub(super) fn review_linked_command(&mut self, side_text: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let choice = match side_text {
            Some(text) => SavedRelationAction::Side { text },
            None => SavedRelationAction::Fork { message_id: None },
        };
        self.load_related_chats_target(None, None, Some(choice), None, w, cx);
    }
    pub(super) fn review_queue_side(&mut self, item: String, revision: u64, issued: Arc<()>, w: &mut Window, cx: &mut Context<Self>) {
        self.load_related_chats_target(None, None, Some(SavedRelationAction::QueuedSide { item, revision }), Some(issued), w, cx);
    }
    fn load_related_chats_target(
        &mut self, source: Option<chat_library::Row>, target: Option<reply_actions::ReplyTarget>,
        preset: Option<SavedRelationAction>, issued_queue: Option<Arc<()>>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        let from_hub = source.is_some() && matches!(&preset,Some(SavedRelationAction::Side { .. }));
        let busy=if from_hub {self.chat_selection_busy()} else {self.busy()};
        if busy || !self.allow_native_navigation(w, cx) {
            return;
        }
        let active = self.saved.sidebar.active.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        self.loading = true;
        let owners=self.navigation_owners();
        let binding=target.clone();
        let original=active.clone();
        let open = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(12);
            let p = active.as_ref().map(|o| o.project_id.as_str());
            let t = active.as_ref().and_then(|o| o.task_id.as_deref());
            let review = if let Some(row) = source {
                if from_hub {
                    OrdinarySavedRelations::review_workspace_side(
                        profile.clone(),(p,t),&row.project_id,&row.id,&row.updated_at,&owners,until,
                    )
                } else { OrdinarySavedRelations::load_search_result(
                    profile.clone(),
                    (p, t),
                    &row.project_id,
                    &row.id,
                    &row.updated_at,
                    until,
                ) }
            } else {
                OrdinarySavedRelations::load(
                    profile.clone(),
                    p.ok_or(musebench_platform::ordinary_profile::ColdComposerError::Stale)?,
                    t.ok_or(musebench_platform::ordinary_profile::ColdComposerError::Stale)?,
                    until,
                )
            }?;
            if binding.as_ref().is_some_and(|r| !t.is_some_and(|task|r.matches(profile,task,until))) {
                return Err(musebench_platform::ordinary_profile::ColdComposerError::Stale);
            }
            Ok(review)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = open.await;
            let _ =
                this.update_in(cx, |this, w, cx| {
                    this.loading = false;
                    if this.saved.sidebar.active!=original || this.selected!=original || this.section!=Section::Code
                        || this.closing || this.opening || !Arc::ptr_eq(&expected_profile,&this.saved.profile) {cx.notify();return;}
                    match result {
                        Ok(review) => {
                            let cut = target.as_ref().and_then(|r|review.messages.iter().position(|m|m.role=="assistant" && m.id==r.message));
                            if target.is_some() && (!review.can_fork || cut.is_none()){
                                this.status="This response is outside the saved fork history.".into();
                                cx.notify();return;
                            }
                            let mut page = cut.map_or(0, |index| (index + 2) / 5);
                            if let Some(choice) = &preset {
                                if this.selected != original || this.section != Section::Code || this.closing
                                    || this.navigation.reviewing_navigation() || !this.navigation.side_text.read(cx).value().is_empty()
                                {
                                    this.status = "The selected chat or form changed. Open linked chats again.".into();
                                    cx.notify();
                                    return;
                                }
                                if let SavedRelationAction::Side { text } = choice {
                                    if !from_hub { this.navigation.side_text.update(cx, |field, cx| {
                                        field.set_value(text.clone(), w, cx);
                                        field.focus(w, cx);
                                    }); }
                                } else if let SavedRelationAction::QueuedSide { item, revision } = choice {
                                    if !issued_queue.as_ref().is_some_and(|issued| this.prompt_queue.side_snapshot_current(issued)) {
                                        this.status = "The queue review changed. Open the prompt again.".into();
                                        cx.notify();
                                        return;
                                    }
                                    let Some(index) = this.prompt_queue.side_source()
                                        .and_then(|queue| review.queued_side_index(queue, item, *revision))
                                    else {
                                        this.status = "This prompt changed or cannot move to a side chat. Refresh the queue.".into();
                                        cx.notify();
                                        return;
                                    };
                                    let preceding = if review.can_fork { 2 + review.messages.len() } else { 1 };
                                    page = (preceding + index) / 5;
                                    this.prompt_queue.dismiss();
                                } else if !review.can_fork {
                                    this.status = "Forking is unavailable for this chat.".into();
                                    cx.notify();
                                    return;
                                }
                            }
                            this.navigation.linked = LinkedChat {
                                page,
                                choice:target.map(|r|SavedRelationAction::Fork{message_id:Some(r.message)}).or(preset),
                                review: Some(Arc::new(review)),
                                profile: Some(expected_profile.clone()),
                                from_hub,
                                ..Default::default()
                            };
                            this.status.clear();
                        }
                        Err(_) => this.status =
                            "This chat’s saved history or project is unavailable for linked chats."
                                .into(),
                    }
                    cx.notify();
                });
        })
        .detach();
    }
    #[cfg(all(test, feature="standalone"))]
    pub(super) fn fixture_confirm_side(&mut self, w:&mut Window,cx:&mut Context<Self>) {
        let review=self.navigation.linked.review.clone().unwrap();
        assert_eq!(review.side_parent_title,"Review the onboarding flow");
        self.confirm_hub_side(&review,w,cx);
    }

    pub(super) fn confirm_hub_side(&mut self, snapshot: &Arc<OrdinarySavedRelations>, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat_selection_busy() || !self.navigation.linked.from_hub() || !self.linked_review_current(snapshot)
            || snapshot.workspace_root().is_none() { return; }
        let Some(choice @ SavedRelationAction::Side { text }) = self.navigation.linked.choice.as_ref() else { return; };
        if !self.hub_request_matches(snapshot.project_id(),text,cx) { return; }
        self.navigate_saved(navigation::Action::Related(snapshot.clone(),choice.clone()),w,cx);
    }

    pub(super) fn project_side_review(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.navigation.linked;
        let (Some(review),Some(SavedRelationAction::Side {text})) = (&state.review,&state.choice) else {return div();};
        let back = review.clone();
        let create = review.clone();
        let root = review.workspace_root();
        let current = self.linked_review_current(review) && root.is_some()
            && self.hub_request_matches(review.project_id(),text,cx);
        let muted = cx.theme().muted_foreground;
        let card = div().flex().flex_col().gap_3().w_full().max_w(px(600.)).mt_8().p_5()
            .rounded(px(16.)).shadow_lg().border_1().border_color(cx.theme().border).bg(cx.theme().popover)
            .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(20.)).child("New side chat"))
            .child(div().text_color(muted).child(format!("{}  /  {}",review.project_name,review.side_parent_title)))
            .child(div().id("ordinary.side.request").max_h(px(210.)).overflow_y_scroll().p_3()
                .rounded_lg().bg(cx.theme().muted).child(text.clone()))
            .child(div().text_sm().text_color(muted).child(if current {
                "Your request will open as a draft. The new chat shares the project files and keeps its own history."
            } else {"The project or chat has changed. Return to the project and review the request again."}))
            .child(div().text_sm().text_color(muted).child(format!("Folder · {}",root.unwrap_or_default())))
            .child(div().flex().items_center().justify_between().gap_2()
                .child(Button::new("ordinary.side.back").ghost().label("Back to project")
                    .on_activate(busy,cx.listener(move|v,_,w,cx|{
                        if !v.navigation.linked.review.as_ref().is_some_and(|r|Arc::ptr_eq(r,&back)) {return;}
                        v.navigation.linked=Default::default();
                        v.open_project_overview(back.project_id().to_owned(),w,cx);
                    })))
                .child(Button::new("ordinary.relation.create").primary().label("Create side chat")
                    .on_activate(busy || !current,cx.listener(move|v,_,w,cx|v.confirm_hub_side(&create,w,cx)))));
        div().flex_1().min_h_0().child(div().id("ordinary.side.page").h_full().flex_1().min_h_0().overflow_y_scroll()
            .child(div().flex().justify_center().px_4().child(card)))
    }

    pub(super) fn saved_relation_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.navigation.linked;
        let mut panel = div().flex().flex_col().gap_2();
        if state.review.is_none() && self.selected.as_ref().and_then(|o|o.task_id.as_ref()).is_some() {
            panel = panel.child(Button::new("ordinary.relation.browse")
                .label("View parent, forks and side chats")
                .on_activate(disabled || self.chat_library.is_open(), cx.listener(|view, _, w, cx| {
                    view.read_current_links(w, cx);
                })));
        }
        if (state.review.is_none()
            && self
                .saved
                .sidebar
                .active
                .as_ref()
                .and_then(|t| t.task_id.as_ref())
                .is_none())
            || self.local_cli.connected_muse()
        {
            return panel;
        }
        let Some(review) = state.review.as_ref() else {
            return panel.child(
                Button::new("ordinary.relation.open")
                    .label("Fork or start a side chat")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, w, cx| this.load_related_chats(None, w, cx)),
                    ),
            );
        };
        let close_review = review.clone();
        let close_text = self.navigation.side_text.read(cx).value().to_string();
        panel = panel
            .child(format!(
                "Linked chats for {} · {}",
                review.project_name, review.title
            ))
            .child(
                Button::new("ordinary.relation.close")
                    .label(if self.side_draft_pending(cx) {
                        "Discard starting draft and close"
                    } else {
                        "Close linked chats"
                    })
                    .on_activate(
                        disabled,
                        cx.listener(move |this, _, w, cx| {
                            if !this.navigation.linked.review.as_ref().is_some_and(|current| Arc::ptr_eq(current, &close_review))
                                || this.navigation.side_text.read(cx).value().as_ref() != close_text.as_str()
                                || this.navigation.side_text.update(cx, |field,cx| field.marked_text_range(w,cx).is_some()) { return; }
                            this.navigation
                                .side_text
                                .update(cx, |field, cx| field.set_value("", w, cx));
                            this.navigation.linked = Default::default();
                            cx.notify();
                        }),
                    ),
            );
        if !self.linked_review_current(review) {
            return panel.child("The selected workspace or conversation changed. Close and reopen this review.");
        }
        let Some(root) = review.workspace_root() else { return panel; };
        // Each choice is rendered from one private source snapshot. Admission checks the snapshot again.
        let mut choices = vec![(
            format!("Fresh side chat under {}", review.side_parent_title),
            SavedRelationAction::Side {
                text: String::new(),
            },
        )];
        if review.can_fork {
            choices.push((
                "Fork all saved messages".into(),
                SavedRelationAction::Fork { message_id: None },
            ));
            choices.extend(review.messages.iter().map(|m| {
                (
                    format!(
                        "Fork from {} · {}",
                        m.role,
                        m.text.chars().take(65).collect::<String>()
                    ),
                    SavedRelationAction::Fork {
                        message_id: Some(m.id.clone()),
                    },
                )
            }));
        }
        choices.extend(review.queue.iter().map(|q| {
            (
                format!(
                    "Move queued {} to a side chat · {}",
                    q.mode,
                    q.text.chars().take(65).collect::<String>()
                ),
                SavedRelationAction::QueuedSide {
                    item: q.id.clone(),
                    revision: q.revision,
                },
            )
        }));
        let pages = choices.len().div_ceil(5);
        for (i, (label, choice)) in choices.into_iter().enumerate().skip(state.page * 5).take(5) {
            let reviewed = review.clone();
            let rendered_page = state.page;
            panel = panel.child(
                Button::new(("ordinary.relation.choice", i))
                    .label(label)
                    .on_activate(
                        disabled || self.side_draft_pending(cx),
                        cx.listener(move |this, _, _, cx| {
                            if !this.linked_review_current(&reviewed) || this.navigation.linked.page != rendered_page { return; }
                            this.navigation.linked.choice = Some(choice.clone());
                            this.navigation.linked.detail = 0;
                            cx.notify();
                        }),
                    ),
            );
        }
        if pages > 1 {
            let reviewed = review.clone(); let rendered_page = state.page;
            panel = panel.child(
                Button::new("ordinary.relation.more")
                    .label("More linked chat options")
                    .on_activate(
                        disabled,
                        cx.listener(move |this, _, _, cx| {
                            if !linked_control_current(this.linked_review_current(&reviewed), rendered_page, this.navigation.linked.page) { return; }
                            this.navigation.linked.page = (this.navigation.linked.page + 1) % pages;
                            cx.notify();
                        }),
                    ),
            );
        }
        let Some(choice) = state.choice.as_ref() else {
            return panel;
        };
        let (summary, details) = match choice {
            SavedRelationAction::Side { .. } => (
                format!("Start a side chat under {}.", review.side_parent_title),
                String::new(),
            ),
            SavedRelationAction::Fork { message_id: None } => (
                "Copy the saved conversation through its latest message.".into(),
                String::new(),
            ),
            SavedRelationAction::Fork {
                message_id: Some(id),
            } => {
                let Some(m) = review.messages.iter().find(|m| m.id == *id) else {
                    return panel;
                };
                (
                    if m.role == "user" {
                        "Copy the history before this prompt and open it as the new draft."
                    } else {
                        "Copy the history through this response."
                    }
                    .into(),
                    m.text.clone(),
                )
            }
            SavedRelationAction::QueuedSide { item, revision } => {
                let Some(q) = review
                    .queue
                    .iter()
                    .find(|q| q.id == *item && q.revision == *revision)
                else {
                    return panel;
                };
                (format!("Move this {} prompt from the queue to the new side chat draft. Files: {}. Images: {}. Annotations: {}.",q.mode,if q.files.is_empty(){"none".into()}else{q.files.join(", ")},q.images,q.annotations),q.text.clone())
            }
        };
        panel = panel.child(summary);
        if !details.is_empty() {
            let chunks = details.chars().count().div_ceil(900).max(1);
            panel = panel.child(
                details
                    .chars()
                    .skip(state.detail * 900)
                    .take(900)
                    .collect::<String>(),
            );
            if chunks > 1 {
                let reviewed = review.clone(); let rendered_detail = state.detail; let expected_choice = choice.clone();
                panel = panel.child(
                    Button::new("ordinary.relation.details")
                        .label("More message text")
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, _, cx| {
                                if !linked_control_current(this.linked_review_current(&reviewed), rendered_detail, this.navigation.linked.detail)
                                    || this.navigation.linked.choice.as_ref() != Some(&expected_choice) { return; }
                                this.navigation.linked.detail =
                                    (this.navigation.linked.detail + 1) % chunks;
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        let reviewed_choice = choice.clone();
        let choice = if matches!(choice, SavedRelationAction::Side { .. }) {
            panel = panel.child(
                Input::new(&self.navigation.side_text)
                    .aria_label("Optional starting draft for the side chat")
                    .disabled(disabled),
            );
            SavedRelationAction::Side {
                text: self.navigation.side_text.read(cx).value().to_string(),
            }
        } else {
            choice.clone()
        };
        let reviewed = review.clone();
        let action = navigation::Action::Related(reviewed.clone(), choice);
        panel = panel.child(div().id("ordinary.relation.impact").role(Role::Group).aria_label("Linked chat impact")
            .child(format!("Conversation: {}", review.title))
            .child(format!("Project: {}", review.project_name))
            .child(format!("Working tree: {root}"))
            .child("The new chat uses these current project files. Your source history and saved draft stay in the source conversation.")
            .child("Unsaved composer and queue edits must be saved or discarded before switching."));
        panel.child(
            Button::new("ordinary.relation.create")
                .label("Create and open linked chat")
                .on_activate(
                    disabled,
                    cx.listener(move |this, _, w, cx| {
                        if !this.linked_review_current(&reviewed) || this.busy()
                            || this.navigation.linked.choice.as_ref() != Some(&reviewed_choice)
                        { return; }
                        if let navigation::Action::Related(_, SavedRelationAction::Side { text }) = &action {
                            if text.as_str() != this.navigation.side_text.read(cx).value().as_ref() { return; }
                        }
                        this.navigation.linked.confirming = matches!(
                            &action,
                            navigation::Action::Related(_, SavedRelationAction::Side { .. })
                        );
                        this.navigate_saved(action.clone(), w, cx);
                        this.navigation.linked.confirming = false;
                    }),
                ),
        )
    }
}
