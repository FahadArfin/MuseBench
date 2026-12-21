use super::*;
use musebench_core::work::creative_edit::controls::Action;
use musebench_core::work::creative_edit::controls::timeline::Change as TimelineChange;
use musebench_core::work::creative_edit::controls::layout::{BoardChange, SelectionAction};

pub(in super::super) enum DirectEdit {
    AddText(String),
    FirstCaption,
    PlaceImage(musebench_core::work::creative_edit::image_placement::Place),
    Manage(Action),
}

impl WorkBrowse {
    pub(super) fn addition_controls(
        &self,
        mut body: Div,
        doc: &WorkDocumentRead,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        for target in &doc.insert_targets {
            let surface = target.id.clone();
            body = body.child(
                Button::new(SharedString::from(format!("startup.work.add.{surface}")))
                    .label(format!("Add text to {}", target.name))
                    .on_activate(
                        self.busy || self.fenced || self.has_unsaved(),
                        cx.listener(move |this, _, _, cx| {
                            this.work.add_default(
                                this.saved.inputs.work_package(),
                                Some(surface.clone()),
                                cx,
                            );
                        }),
                    ),
            );
        }
        if doc.kind == "video" && !doc.has_captions {
            body = body.child(
                Button::new("startup.work.add.caption")
                    .label("Add first caption at 0 seconds")
                    .on_activate(
                        self.busy || self.fenced || self.has_unsaved(),
                        cx.listener(|this, _, _, cx| {
                            this.work
                                .add_default(this.saved.inputs.work_package(), None, cx);
                        }),
                    ),
            );
        }
        body
    }
    fn add_default(
        &mut self,
        package: WorkPackage,
        target: Option<String>,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let (action, label) = match target {
            Some(surface) => (DirectEdit::AddText(surface), "Text layer added"),
            None => (DirectEdit::FirstCaption, "Caption added"),
        };
        self.apply_direct(package, action, label, cx);
    }
    pub(in super::super) fn apply_direct(
        &mut self,
        package: WorkPackage,
        action: DirectEdit,
        label: &'static str,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let Some((id, revision, doc)) = &self.selected else {
            return;
        };
        let allowed = match &action {
            DirectEdit::PlaceImage(place) => place.reviewed(&doc.insert_targets,&doc.controls) && self.media_sources.as_ref().is_some_and(|s|s.visible(&place.asset,&place.hash,cx)),
            DirectEdit::AddText(surface) => doc.insert_targets.iter().any(|t| t.id == *surface),
            DirectEdit::FirstCaption => doc.kind == "video" && !doc.has_captions,
            DirectEdit::Manage(action) => action.permitted(&doc.controls),
        };
        if !allowed {
            return;
        }
        let table_edit = matches!(&action, DirectEdit::Manage(Action::Table(_)));
        let transcript_edit = matches!(&action, DirectEdit::Manage(Action::Timeline(TimelineChange::AppendTranscript(_))));
        let canvas = match &action {
            DirectEdit::Manage(Action::Transform(t)) => Some(t.ids.clone()),
            DirectEdit::Manage(Action::Image { id, .. }) => Some(vec![id.clone()]),
            DirectEdit::Manage(Action::Align(t)) => Some(t.ids.clone()),
            DirectEdit::Manage(Action::Selected(t)) => Some(if matches!(&t.operation, SelectionAction::Delete) {
                Vec::new()
            } else { t.ids.clone() }),
            _=>None,
        };
        let adding_layer = matches!(&action, DirectEdit::Manage(Action::Board { change: BoardChange::AddShape(_) | BoardChange::Paste(_), .. })
            | DirectEdit::PlaceImage(_) | DirectEdit::AddText(_));
        let prior_layers = doc.controls.canvas().filter(|_| adding_layer).map(|board| {
            (board.active.clone(), board.hit_layers.iter().map(|l| l.id.clone()).collect::<std::collections::HashSet<_>>())
        });
        let prior_clips = match &action {
            DirectEdit::Manage(Action::Timeline(TimelineChange::Insert { .. } | TimelineChange::AddTitle { .. })) =>
                doc.controls.timeline.as_ref().map(|t| t.index.clone()),
            _ => None,
        };
        let inserted_clip = prior_clips.is_some()
            || matches!(&action, DirectEdit::Manage(Action::Timeline(TimelineChange::SplitAll(_))));
        let added_track = match &action {
            DirectEdit::Manage(Action::Timeline(TimelineChange::AddTrack(_))) =>
                doc.controls.timeline.as_ref().map(|t| t.tracks.len()),
            _ => None,
        };
        let mut selected_clip=match &action {
            DirectEdit::Manage(Action::Timeline(TimelineChange::AddTrack(_))) => None,
            DirectEdit::Manage(Action::Timeline(_))=>self.objects.as_ref().and_then(|p|p.active_clip()).map(str::to_owned),
            _=>None,
        };
        let selected_animation = match &action {
            DirectEdit::Manage(Action::Animation(_)) =>
                self.objects.as_ref().and_then(|p| p.active_animation()).map(str::to_owned),
            _ => None,
        };
        let prior_captions = match &action {
            DirectEdit::FirstCaption | DirectEdit::Manage(Action::AddCaption { .. } | Action::Split { .. }) =>
                doc.controls.timeline.as_ref().map(|t| t.captions.clone()),
            _ => None,
        };
        let mut selected_caption = match &action {
            DirectEdit::Manage(Action::CaptionStyle { id, .. } | Action::Start { id, .. }
                | Action::End { id, .. }) => Some(id.clone()),
            _ => None,
        };
        let story_index = match &action {
            DirectEdit::Manage(Action::Storyboard(op)) => doc.controls.storyboard.as_ref()
                .and_then(|story| op.selected_index(story)),
            _ => None,
        };
        let item = id.clone();
        let revision = *revision;
        let kind = doc.kind.clone();
        let title = doc.title.clone();
        use musebench_core::work::creative_edit::controls::DeckAction;
        let mut slide = doc.slide_id.clone();
        let mut before_insert = None;
        if let DirectEdit::Manage(Action::Deck { action, .. }) = &action {
            if let Some(active) = &doc.controls.slide {
                match action {
                    DeckAction::Remove => slide = active.neighbor_after_removal().map(str::to_owned),
                    DeckAction::Duplicate | DeckAction::AddBlank | DeckAction::AddTitle
                    | DeckAction::AddContent | DeckAction::AddSection => before_insert = Some(active.clone()),
                    _ => {}
                }
            }
        }
        let recovery=self.objects.as_mut().and_then(|p|p.save_layout_recovery(cx));
        let owner = self.owner.clone();
        let generation = self.generation;
        self.busy = true;
        self.notice = Some("Saving Work edit…".into());
        let job = cx.background_executor().spawn(async move {
            let mut slot = owner.lock().map_err(|_| WorkSaveError::Unknown)?;
            let library = slot.as_mut().ok_or(WorkSaveError::Rejected)?;
            if let Some((ticket,text))=&recovery {
                // Do not advance the saved revision if the pending layout could
                // not first be preserved. The failure path restores its editor.
                let mut session = ticket.lock().map_err(|_| WorkSaveError::Rejected)?;
                session.checkpoint(library,text).map_err(|_| WorkSaveError::Rejected)?;
            }
            if let DirectEdit::Manage(edit @ Action::Table(_)) = &action {
                let (saved, read) = library.edit_reviewed_table(&package, &item, revision, edit)?;
                let recovery_warning = recovery.as_ref().is_some_and(|(ticket,_)|
                    ticket.lock().map_or(true, |mut session| session.clear(library).is_err()));
                return Ok((saved, read, None, None, recovery_warning));
            }
            let operation = match &action {
                DirectEdit::PlaceImage(place)=>CreativeChange::PlaceImage(place),
                DirectEdit::AddText(surface) => CreativeChange::AddText { surface },
                DirectEdit::FirstCaption => CreativeChange::FirstCaption,
                DirectEdit::Manage(action) => CreativeChange::Manage(action),
            };
            let saved = library.edit_creative(&package, &item, revision, operation)?;
            let recovery_warning=recovery.as_ref().is_some_and(|(ticket,_)|ticket.lock().map_or(true,|mut session|session.clear(library).is_err()));
            let read = library.open_written_selection(&saved, &title, &kind, slide.as_deref()).and_then(|doc|{
                if let (Some(before), Some(after)) = (&before_insert, &doc.controls.slide) {
                    if let Some(position) = before.inserted_position(after) {
                        return library.select_slide(&saved.item_id, saved.revision, position);
                    }
                }
                if let Some(before) = prior_captions.as_ref() {
                    selected_caption = doc.controls.timeline.as_ref()
                        .and_then(|t| t.captions.inserted_since(before));
                }
                if let Some(id) = selected_caption.as_deref() {
                    if let Some(page) = doc.controls.timeline.as_ref().and_then(|t| t.captions.page_of(id))
                        .filter(|page| *page != doc.paragraph_page) {
                        return library.caption_page(&saved.item_id, saved.revision, page);
                    }
                }
                // The authority allocates the new clip ID. Recover it only from
                // the confirmed revision, including clips beyond this page.
                if let (Some(before), Some(after)) = (prior_clips.as_ref(), doc.controls.timeline.as_ref()) {
                    let known: std::collections::HashSet<_> = before.entries().iter().map(|e| e.id.as_str()).collect();
                    let mut added = after.index.entries().iter().filter(|e| !known.contains(e.id.as_str()));
                    if let (Some(clip), None) = (added.next(), added.next()) {
                        selected_clip = Some(clip.id.clone());
                    }
                }
                if let DirectEdit::Manage(Action::Timeline(TimelineChange::SplitAll(plan))) = &action {
                    if let Some(after) = doc.controls.timeline.as_ref() {
                        if let Some(right) = plan.right_clip(after, selected_clip.as_deref()) {
                            selected_clip = Some(right);
                        }
                    }
                }
                // Moving a clip between tracks can also move it to a different inspector page.
                if let (Some(id), Some(timeline)) = (selected_clip.as_deref(), doc.controls.timeline.as_ref()) {
                    if timeline.clip(id).is_none() && timeline.index.entries().iter().any(|e| e.id == id) {
                        return library.clip_page(&saved.item_id, saved.revision, id);
                    }
                }
                // Sorted keyframes can cross inspector pages after a move.
                let page = doc.controls.animation.as_ref().and_then(|a| a.index.page(selected_animation.as_deref()?));
                let page = page.or_else(|| story_index.map(|i| i / musebench_core::work::creative_edit::controls::storyboard::PAGE_SIZE));
                if let Some(page)=page.filter(|p|*p!=doc.paragraph_page){
                    library.document(&saved.item_id,saved.revision,doc.text_page,page)
                }else{Ok(doc)}
            });
            Ok((saved, read, selected_clip, selected_caption, recovery_warning))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let work = &mut this.work;
                if work.generation != generation {
                    return;
                }
                work.busy = false;
                match result {
                    Ok((receipt, read, selected_clip, selected_caption, recovery_warning)) => {
                        work.notice = Some(format!("{label} in revision {}.{}", receipt.revision, if recovery_warning {" Encrypted recovery could not be cleared; review it next time."}else{""}));
                        work.media_sources=None;
                        work.versions=None;
                        if let Some(panel) = &mut work.objects {
                            if table_edit {
                                panel.refresh_table(read.as_ref().ok(), receipt.revision);
                            } else {
                                panel.reset_selection();
                            }
                            if let Some(id)=selected_clip{panel.restore_clip(id);}
                        }
                        if let Ok(read) = read {
                            if let (Some(panel), Some(id)) = (&mut work.objects, selected_caption) {
                                panel.restore_caption(&read, id);
                            }
                            if inserted_clip || added_track.is_some() {
                                if let Some(panel) = &mut work.objects { panel.reveal_timeline_insert(&read, added_track); }
                            }
                            if let (Some(panel), Some(index)) = (&mut work.objects, story_index) {
                                panel.restore_story_scene(&read, index);
                            }
                            let timed = read.controls.animation.is_some() || read.controls.timeline.is_some();
                            let canvas = canvas.or_else(|| {
                                let (surface, known) = prior_layers.as_ref()?;
                                let board = read.controls.canvas().filter(|b| &b.active == surface)?;
                                let added = board.hit_layers.iter().filter(|l| !known.contains(&l.id))
                                    .map(|l| l.id.clone()).collect::<Vec<_>>();
                                (!added.is_empty()).then_some(added)
                            });
                            work.selected = Some((receipt.item_id, receipt.revision, read));
                            if timed { work.refresh_edited_frame(this.saved.inputs.work_package(), cx); }
                            if let Some(ids)=canvas {work.refresh_edited_canvas(this.saved.inputs.work_package(),&ids,cx);}
                        } else {
                            work.selected = None;
                            work.request(Request::Library(None), cx);
                        }
                    }
                    Err(WorkSaveError::Unknown) => {
                        if table_edit {
                            if let Some(panel) = &mut work.objects { panel.table_failed(); }
                        }
                        let layout=work.objects.as_mut().is_some_and(|p|p.restore_layout());
                        work.fenced = true;
                        work.notice = Some(if transcript_edit {
                            "Appending transcript captions could not be confirmed. Reopen the saved revision and inspect its captions before trying again. The saved transcription job is unaffected; no provider upload was sent."
                        } else if layout {
                            "The layout edit could not be confirmed. Verify the recovery copy before closing, leave existing recovery untouched, or explicitly discard. Reopen the workspace to review its saved revision."
                        } else {
                            "The edit could not be confirmed. Reopen the workspace to review its saved revision."
                        }.into());
                    }
                    Err(WorkSaveError::Paste(reason)) => {
                        use musebench_core::work::creative_edit::controls::layout::PasteError;
                        work.notice = Some(match reason {
                            PasteError::DocumentMismatch => "Copy or cut layers again in this project before pasting.",
                            PasteError::InactiveSurface => "Select the destination artboard and paste again.",
                            PasteError::CapacityExceeded => "Pasting would exceed the artboard or project limit. Remove layers first.",
                            PasteError::InvalidIdCount | PasteError::DuplicateId => "Layer identities could not be allocated. Try pasting again.",
                            PasteError::InvalidBoard | PasteError::InvalidGeometry => "The saved layers could not be verified. Review the artboard and copy them again.",
                        }.into());
                    }
                    Err(_) => {
                        if table_edit {
                            if let Some(panel) = &mut work.objects { panel.table_failed(); }
                            work.notice = Some("The table could not be saved. Copy the preview or discard it and reopen the item.".into());
                            cx.notify();
                            return;
                        }
                        if work.objects.as_mut().is_some_and(|p|p.restore_layout()){
                            work.notice=Some("The layout edit could not be saved. Your values are still visible. Verify and keep recovery before closing, leave existing recovery untouched, or explicitly discard. Reopen the saved item before applying changes.".into());
                            cx.notify();return;
                        }
                        work.selected = None;
                        work.notice = Some(if transcript_edit {
                            "Appending transcript captions was rejected. Reopen the saved project and its transcription job to inspect the current revision. No provider upload was sent."
                        } else { "The saved item changed or is busy. Reopen it before editing." }.into());
                        work.request(Request::Library(None), cx);
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
