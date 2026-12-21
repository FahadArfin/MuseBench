use super::*;

#[derive(Default)]
pub(super) struct QueueUi {
    review: Option<Review>,
    reload_after_hold: Option<(Target, String)>,
    edit: Option<Edit>,
    remove: Option<usize>,
    send: Option<(String,u64)>,
    pub(super) uncertain: bool,
}
struct Review {
    target: Target,
    selection: String,
    items: Vec<OrdinaryCodeQueueItem>,
    enabled: bool,
    paused: bool,
    held: bool,
}
struct Edit {
    id: String,
    revision: u64,
    mode: String,
    input: Entity<TextareaState>,
}
#[derive(Clone, Copy)]
pub(super) enum Action {
    Pause,
    BeginEdit(usize),
    Enabled(bool),
    Earlier(usize),
    Later(usize),
    Remove(usize),
    Save,
}

impl OrdinaryCodeView {
    pub(super) fn queue_edit_open(&self) -> bool {
        self.saved_queue.edit.is_some()
    }
    pub(super) fn receive_queue_review(
        &mut self,
        target: &Target,
        selection: &str,
        page: &OrdinaryCodeSectionPage,
    ) {
        self.saved_queue.review = None;
        self.saved_queue.remove = None;
        self.saved_queue.send = None;
        if self.saved_queue.edit.is_some()
            || page.target.project_id != target.project_id
            || page.target.task_id != target.task_id
            || !matches!(page.section, OrdinaryCodeSection::Queue)
            || page.next_cursor.is_some()
            || page.items.len() != 1
        {
            return;
        }
        let OrdinaryCodeData::Inline(OrdinaryCodeSectionValue::Queue(queue)) = &page.items[0]
        else {
            return;
        };
        let OrdinaryCodeData::Inline(items) = &queue.items else {
            return;
        };
        if items.len() > 5
            || items
                .iter()
                .enumerate()
                .any(|(i, row)| items[..i].iter().any(|old| old.id == row.id))
        {
            return;
        }
        self.saved_queue.review = Some(Review {
            target: target.clone(),
            selection: selection.into(),
            items: items.clone(),
            enabled: queue.queue_enabled != Some(false),
            paused: queue.queue_paused == Some(true),
            held: queue.queue_hold == Some(true),
        });
    }
    fn queue_review_current(&self) -> bool {
        !self.closing
            && !self.stale
            && !self.actor_stopped
            && !self.saved_queue.uncertain
            && self.pending.is_none()
            && !self.dirty()
            && !self.instructions_dirty()
            && !self.instructions_uncertain
            && !self.memories.dirty()
            && !self.memories.uncertain
            && !self.speech.busy()
            && self.saved_queue.review.as_ref().is_some_and(|r| {
                self.snapshot.as_ref().is_some_and(|s| {
                    s.selection == r.selection
                        && s.active.as_ref().is_some_and(|t| {
                            t.project_id == r.target.project_id && t.task_id == r.target.task_id
                        })
                })
            })
    }
    pub(super) fn reviewed_workflow_queue(&self) -> Option<Vec<String>> {
        if !self.queue_review_current() { return None; }
        let review=self.saved_queue.review.as_ref()?;
        if !review.enabled||!review.paused {return None;}
        review.items.iter().map(|row|match &row.text {
            OrdinaryCodeData::Inline(text)=>Some(format!("{} · mode {} · files {} · images {} · annotations {}",text,row.mode,draft_attachment_count(&row.files),draft_attachment_count(&row.images),draft_attachment_count(&row.annotations))),
            OrdinaryCodeData::Reference(_)=>None,
        }).collect()
    }
    fn begin_queue_edit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.queue_review_current() || self.saved_queue.edit.is_some() {
            return;
        }
        if self.saved_queue.review.as_ref().is_some_and(|r| !(r.paused && r.held)) {
            self.submit_queue_action(Action::BeginEdit(index), window, cx);
            return;
        }
        let Some(row) = self
            .saved_queue
            .review
            .as_ref()
            .and_then(|r| r.items.get(index))
        else {
            return;
        };
        let OrdinaryCodeData::Inline(text) = &row.text else {
            self.status = "Load the complete queued text before editing it.".into();
            return;
        };
        if !editable(row) || text.encode_utf16().count() > 16000 {
            return;
        }
        let text = text.clone();
        let id = row.id.clone();
        let revision = row.revision.unwrap_or(0);
        let mode = row.mode.clone();
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8));
        input.update(cx, |input, cx| input.set_value(text, window, cx));
        self.saved_queue.edit = Some(Edit {
            id,
            revision,
            mode,
            input,
        });
        self.saved_queue.remove = None;
        self.status="Edit only the queued text. Its saved mode, attachments and workflow metadata are kept.".into();
    }
    fn submit_queue_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if !self.queue_review_current() {
            return;
        }
        let Some(review) = self.saved_queue.review.as_ref() else {
            return;
        };
        let Some(task_id) = review.target.task_id.clone() else {
            return;
        };
        let project_id = review.target.project_id.clone();
        let selection = review.selection.clone();
        let op = match action {
            Action::BeginEdit(index) => {
                let Some(row) = review.items.get(index).filter(|row| editable(row)) else {
                    return;
                };
                OrdinaryCodeOperation::CodeQueueBeginEdit(OrdinaryCodeQueueBeginEditParams {
                    target: OrdinaryCodeQueueBeginEditParamsTarget {
                        project_id,
                        task_id: Some(task_id.clone()),
                    },
                    expected: OrdinaryCodeQueueBeginEditParamsExpected { selection },
                    task_id,
                    id: row.id.clone(),
                    expected_revision: row.revision.unwrap_or(0),
                })
            }
            Action::Enabled(enabled) => {
                OrdinaryCodeOperation::CodeQueueEnabled(OrdinaryCodeQueueEnabledParams {
                    target: OrdinaryCodeQueueEnabledParamsTarget {
                        project_id,
                        task_id: Some(task_id.clone()),
                    },
                    expected: OrdinaryCodeQueueEnabledParamsExpected { selection },
                    task_id,
                    enabled,
                })
            }
            Action::Pause => OrdinaryCodeOperation::CodeQueuePause(OrdinaryCodeQueuePauseParams {
                target: OrdinaryCodeQueuePauseParamsTarget {
                    project_id,
                    task_id: Some(task_id),
                },
                expected: OrdinaryCodeQueuePauseParamsExpected { selection },
            }),
            Action::Earlier(index) | Action::Later(index) => {
                if self.saved_queue.edit.is_some() {
                    return;
                }
                let Some(row) = review.items.get(index) else {
                    return;
                };
                let before_id = match action {
                    Action::Earlier(_) if index > 0 => Some(review.items[index - 1].id.clone()),
                    Action::Later(_) if index + 1 < review.items.len() => {
                        review.items.get(index + 2).map(|r| r.id.clone())
                    }
                    _ => return,
                };
                OrdinaryCodeOperation::CodeQueueMove(OrdinaryCodeQueueMoveParams {
                    target: OrdinaryCodeQueueMoveParamsTarget {
                        project_id,
                        task_id: Some(task_id.clone()),
                    },
                    expected: OrdinaryCodeQueueMoveParamsExpected { selection },
                    task_id,
                    id: row.id.clone(),
                    before_id,
                })
            }
            Action::Remove(index) => {
                if self.saved_queue.edit.is_some() || self.saved_queue.remove != Some(index) {
                    return;
                }
                let Some(row) = review.items.get(index) else {
                    return;
                };
                if row.delivery.as_deref() == Some("sending") {
                    return;
                }
                OrdinaryCodeOperation::CodeQueueRemove(OrdinaryCodeQueueRemoveParams {
                    target: OrdinaryCodeQueueRemoveParamsTarget {
                        project_id,
                        task_id: Some(task_id.clone()),
                    },
                    expected: OrdinaryCodeQueueRemoveParamsExpected { selection },
                    task_id: Some(task_id),
                    id: row.id.clone(),
                    expected_revision: Some(row.revision.unwrap_or(0)),
                })
            }
            Action::Save => {
                if !(review.paused && review.held) { return; }
                let Some(edit) = self.saved_queue.edit.as_ref() else {
                    return;
                };
                if edit.input.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                }) {
                    self.status = "Finish composing the queued text before saving.".into();
                    return;
                }
                let text = edit.input.read(cx).value().to_string();
                if text.is_empty() || text.trim() != text || text.encode_utf16().count() > 16000 {
                    self.status="Use nonempty queued text up to 16,000 characters without surrounding spaces.".into();
                    return;
                }
                OrdinaryCodeOperation::CodeQueueEdit(OrdinaryCodeQueueEditParams {
                    target: OrdinaryCodeQueueEditParamsTarget {
                        project_id,
                        task_id: Some(task_id.clone()),
                    },
                    expected: OrdinaryCodeQueueEditParamsExpected { selection },
                    task_id,
                    id: edit.id.clone(),
                    expected_revision: edit.revision,
                    text,
                    mode: if edit.mode == "plan" {
                        OrdinaryCodeQueueEditParamsMode::V1
                    } else {
                        OrdinaryCodeQueueEditParamsMode::V0
                    },
                    annotations: None,
                })
            }
        };
        if !self.available(op.method()) {
            return;
        }
        self.send(Pending::QueueMutation, op);
    }
    pub(super) fn receive_queue_mutation(&mut self, result: &OrdinaryCodeResult) {
        self.stale = true;
        let reviewed = self.saved_queue.review.take();
        self.saved_queue.remove = None;
        if matches!(result, OrdinaryCodeResult::CodeQueueBeginEdit(_))
            && result.mutation_identity().is_some_and(|receipt| matches!(receipt.outcome, OrdinaryCodeOutcome::Applied))
        {
            self.saved_queue.reload_after_hold = reviewed.map(|r| (r.target, r.selection));
            self.status = "Queue paused. Reloading the saved prompts…".into();
            self.refresh();
            return;
        }
        match result.mutation_identity().map(|v|v.outcome) {
            Some(OrdinaryCodeOutcome::Applied)=>{self.saved_queue.edit=None;self.status="Saved queue updated. Reload the source and saved queue before another change. No request was sent.".into();},
            Some(OrdinaryCodeOutcome::Unknown)=>{self.saved_queue.uncertain=true;self.status="Queue update outcome is unknown. Keep the edited text; reopen the source before making another change.".into();},
            _=>self.status="Queue update was rejected. Your edited text is retained; reload and review before trying again.".into(),
        }
    }
    pub(super) fn reload_held_queue(&mut self) {
        let Some((owner, selection)) = self.saved_queue.reload_after_hold.take() else {
            return;
        };
        if self.snapshot.as_ref().is_some_and(|s|
            s.selection == selection && s.active.as_ref().is_some_and(|t|
                t.project_id == owner.project_id && t.task_id == owner.task_id))
        {
            self.load_details(task_details::Section::Queue);
        }
    }
    fn queue_plan_head(&self)->Option<crate::ordinary_code_actor::ReviewedQueuePlan>{
        if !self.queue_review_current() || self.saved_queue.edit.is_some() || !self.available(OrdinaryCodeMethod::CodeQueueSend){return None}
        let r=self.saved_queue.review.as_ref()?;
        if !r.enabled || !self.plan_connection.as_ref().is_some_and(|(t,s)|s==&r.selection&&t.project_id==r.target.project_id&&t.task_id==r.target.task_id){return None}
        crate::ordinary_code_actor::ReviewedQueuePlan::from_head(&r.target,&r.selection,r.items.first()?)
    }

    fn deliver_reviewed_queue_head(&mut self){
        let Some(head)=self.queue_plan_head() else{return};
        let Some(review)=self.saved_queue.review.as_ref() else{return};
        let Some(row)=review.items.first() else{return};
        if !self.saved_queue.send.as_ref().is_some_and(|(id,rev)|id==&row.id&&*rev==row.revision.unwrap_or(0)){return}
        let (target,selection)=(review.target.clone(),review.selection.clone());
        self.saved_queue.send=None;
        self.submit_reviewed_queue_plan(head,target,selection);
    }

    pub(super) fn finish_queue_delivery(&mut self,review:&PromptRefresh,result:Option<&OrdinaryCodeResult>){
        self.saved_queue.send=None;self.saved_queue.review=None;
        self.saved_queue.reload_after_hold=Some((review.target.clone(),review.selection.clone()));
        self.stale=true;
        let receipt=match result {Some(OrdinaryCodeResult::CodeQueueSend(r))=>Some(r),_=>None};
        self.saved_queue.uncertain=receipt.is_none_or(|r|matches!(r.outcome,OrdinaryCodeOutcome::Unknown));
        self.status=match receipt.map(|r|&r.outcome){
            Some(OrdinaryCodeOutcome::Applied)=>"Muse accepted the selected queued plan. Reloading history and the remaining queue.",
            Some(OrdinaryCodeOutcome::Rejected)=>"Muse did not accept this queued plan. Reload the queue to see its current delivery state.",
            _=>"Delivery is uncertain. Review the queue and saved run history before sending another plan.",
        }.into();
        self.history.clear();self.refresh();
    }
    pub(super) fn queue_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let blocked = busy || !self.queue_review_current();
        if let Some(edit) = &self.saved_queue.edit {
            panel=panel.child(div().id("ordinary.queue.edit.notice").role(Role::Status).child("Queued text edit · saved attachments, mode and metadata are kept. This does not send the request."))
                .child(Textarea::new(&edit.input).aria_label("Saved queued prompt text").disabled(busy||self.closing))
                .child(Button::new("ordinary.queue.edit.save").label("Save queued text").on_activate(blocked||!self.available(OrdinaryCodeMethod::CodeQueueEdit), cx.listener(|this,_,window,cx|{this.submit_queue_action(Action::Save,window,cx);cx.notify();})))
                .child(Button::new("ordinary.queue.edit.discard").label("Discard queued text edit").on_activate(busy, cx.listener(|this,_,_,cx|{this.saved_queue.edit=None;this.saved_queue.remove=None;this.status="Local queued text edit discarded. Saved queue unchanged by this action.".into();cx.notify();})));
        }
        let Some(review) = &self.saved_queue.review else {
            return panel;
        };
        if !self.snapshot.as_ref().is_some_and(|s| {
            s.selection == review.selection
                && s.active.as_ref().is_some_and(|t| {
                    t.project_id == review.target.project_id && t.task_id == review.target.task_id
                })
        }) {
            return panel;
        }
        panel = panel.child(
            Button::new("ordinary.queue.pause")
                .label("Pause saved queue")
                .on_activate(
                    blocked
                        || self.saved_queue.edit.is_some()
                        || !self.available(OrdinaryCodeMethod::CodeQueuePause), cx.listener(|this, _, window, cx| {
                    this.submit_queue_action(Action::Pause, window, cx);
                    cx.notify();
                })),
        );
        let enabled = review.enabled;
        panel = panel.child(
            Button::new("ordinary.queue.enabled")
                .label(if enabled {
                    "Disable local queue"
                } else {
                    "Enable local queue (stays paused)"
                })
                .on_activate(
                    blocked
                        || self.saved_queue.edit.is_some()
                        || !self.available(OrdinaryCodeMethod::CodeQueueEnabled), cx.listener(move |this, _, window, cx| {
                    this.submit_queue_action(Action::Enabled(!enabled), window, cx);
                    cx.notify();
                })),
        );
        if let Some(row)=review.items.first().filter(|_| self.queue_plan_head().is_some()) {
            let revision=row.revision.unwrap_or(0);
            if self.saved_queue.send.as_ref().is_some_and(|(id,r)|id==&row.id&&*r==revision){
                if let OrdinaryCodeData::Inline(text)=&row.text{
                    let options=serde_json::to_value(&row.run_options).unwrap_or_default();
                    let description=format!("Read-only plan · {} · {} reasoning · {} budget\n{}",options["model"].as_str().unwrap_or("default model"),options["reasoning"].as_str().unwrap_or("default"),options["budget"].as_str().unwrap_or("default"),text);
                    panel=panel.child(div().id("ordinary.queue.send.review").role(Role::Group).child(description))
                        .child(Button::new("ordinary.queue.send.keep").label("Keep plan in queue").on_activate(blocked,cx.listener(|this,_,_,cx|{this.saved_queue.send=None;cx.notify();})))
                        .child(Button::new("ordinary.queue.send.confirm").label("Send this queued plan to Muse").on_activate(blocked,cx.listener(|this,_,_,cx|{this.deliver_reviewed_queue_head();cx.notify();})));
                }
            }else{
                let id=row.id.clone();panel=panel.child(Button::new("ordinary.queue.send.review-head").label("Review first queued plan for Muse")
                    .on_activate(blocked,cx.listener(move|this,_,_,cx|{if this.queue_plan_head().is_some(){this.saved_queue.send=Some((id.clone(),revision));cx.notify();}})));
            }
        }
        for (index, row) in review.items.iter().enumerate() {
            let ordinal = index + 1;
            let unready = blocked || self.saved_queue.edit.is_some();
            panel = panel.child(
                div()
                    .id(SharedString::from(format!("ordinary.queue.manage.{index}")))
                    .role(Role::Group)
                    .aria_label(format!("Manage saved queued prompt {ordinal}"))
                    .child(
                        Button::new(SharedString::from(format!("ordinary.queue.edit.{index}")))
                            .label(if review.paused && review.held {
                                format!("Edit text of queued prompt {ordinal}")
                            } else {
                                format!("Pause queue to edit prompt {ordinal}")
                            })
                            .on_activate(
                                unready
                                    || !editable(row)
                                    || (!(review.paused && review.held) && !self.available(OrdinaryCodeMethod::CodeQueueBeginEdit))
                                    || !self.available(OrdinaryCodeMethod::CodeQueueEdit), cx.listener(move |this, _, window, cx| {
                                this.begin_queue_edit(index, window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!(
                            "ordinary.queue.earlier.{index}"
                        )))
                        .label(format!("Move queued prompt {ordinal} earlier"))
                        .on_activate(
                            unready
                                || index == 0
                                || !self.available(OrdinaryCodeMethod::CodeQueueMove), cx.listener(
                            move |this, _, window, cx| {
                                this.submit_queue_action(Action::Earlier(index), window, cx);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        Button::new(SharedString::from(format!("ordinary.queue.later.{index}")))
                            .label(format!("Move queued prompt {ordinal} later"))
                            .on_activate(
                                unready
                                    || index + 1 == review.items.len()
                                    || !self.available(OrdinaryCodeMethod::CodeQueueMove), cx.listener(move |this, _, window, cx| {
                                this.submit_queue_action(Action::Later(index), window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("ordinary.queue.remove.{index}")))
                            .label(format!("Review removal of queued prompt {ordinal}"))
                            .on_activate(
                                unready
                                    || row.delivery.as_deref() == Some("sending")
                                    || !self.available(OrdinaryCodeMethod::CodeQueueRemove), cx.listener(move |this, _, _, cx| {
                                if this.queue_review_current() {
                                    this.saved_queue.remove = Some(index);
                                }
                                cx.notify();
                            })),
                    ),
            );
            let side_id=row.id.clone();let side_revision=row.revision.unwrap_or(0);
            panel=panel.child(Button::new(SharedString::from(format!("ordinary.queue.side.{index}")))
                .label(format!("Review queued prompt {ordinal} for side chat"))
                .on_activate(unready||!super::side_chats::side_queue_eligible(row)||!self.available(OrdinaryCodeMethod::CodeQueueSide), cx.listener(move|this,_,window,cx|{this.review_side_chat(Some((side_id.clone(),side_revision)),window,cx);cx.notify();})));
            if self.saved_queue.remove == Some(index) {
                panel=panel.child(div().id("ordinary.queue.remove.review").role(Role::Status).child(format!("Remove saved queued prompt {ordinal}? Its saved attachments are removed from this queue entry. Any previous delivery outcome is unchanged and remains unverified.")))
                .child(Button::new("ordinary.queue.remove.keep").label("Keep queued prompt").on_activate(busy, cx.listener(|this,_,_,cx|{this.saved_queue.remove=None;cx.notify();})))
                .child(Button::new("ordinary.queue.remove.confirm").label(format!("Confirm remove queued prompt {ordinal}")).on_activate(blocked, cx.listener(move|this,_,window,cx|{this.submit_queue_action(Action::Remove(index),window,cx);cx.notify();})));
            }
        }
        panel
    }
}
fn editable(row: &OrdinaryCodeQueueItem) -> bool {
    matches!(&row.text, OrdinaryCodeData::Inline(text) if text.encode_utf16().count() <= 16000)
        && matches!(row.mode.as_str(), "chat" | "plan")
        && !matches!(row.delivery.as_deref(), Some("sending" | "unknown"))
        && row.revision.unwrap_or(0) < 9007199254740991
}

#[cfg(test)]
mod tests {
    use super::{editable, OrdinaryCodeQueueItem};
    use serde_json::json;
    #[test]
    fn queued_text_edit_requires_loaded_text_known_mode_and_known_delivery() {
        let row = |patch: serde_json::Value| {
            let mut value = json!({"id":"q","text":"café","mode":"plan","files":[],"images":[],"annotations":[],"runOptions":{}});
            for (k, v) in patch.as_object().unwrap() {
                value[k] = v.clone();
            }
            serde_json::from_value::<OrdinaryCodeQueueItem>(value).unwrap()
        };
        assert!(editable(&row(json!({}))));
        assert!(!editable(&row(json!({"delivery":"unknown"}))));
        assert!(!editable(&row(json!({"delivery":"sending"}))));
        assert!(!editable(&row(json!({"mode":"unsupported"}))));
        assert!(!editable(&row(json!({"revision":9007199254740991_u64}))));
        assert!(!editable(&row(
            json!({"text":{"kind":"contentRef","bodyRef":"opaque","encoding":"utf8","bytes":100,"characters":100,"hash":"a".repeat(64)}})
        )));
    }
}
