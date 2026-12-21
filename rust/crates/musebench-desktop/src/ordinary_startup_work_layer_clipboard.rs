use super::*;
use musebench_core::work::creative_edit::controls::layout::BoardChange;

impl WorkBrowse {
    pub(in super::super::super) fn transfer_canvas_layers(
        &mut self,
        transfer: LayerTransfer,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let Some((item, revision, doc)) = &self.selected else { return; };
        let Some(board) = &doc.controls.boards else { return; };
        let ids = self.objects.as_ref()
            .map(|panel| panel.selected_layer_ids(item, *revision, &board.active))
            .unwrap_or_default();
        let clipboard = if transfer == LayerTransfer::Paste {
            let Some(clip) = self.canvas_clipboard.as_ref().filter(|c| c.belongs_to(item)) else {
                self.notice = Some("Copy or cut layers in this project before pasting.".into());
                cx.notify();
                return;
            };
            if !clip.fits(board) {
                self.notice = Some("Pasting these layers would exceed the artboard or project limit.".into());
                cx.notify();
                return;
            }
            Some(clip.clone())
        } else {
            if ids.is_empty() {
                self.notice = Some("Select one or more layers first.".into());
                cx.notify();
                return;
            }
            if transfer == LayerTransfer::Cut && !board.hit_layers.iter()
                .any(|n| !n.locked && ids.contains(&n.id)) {
                self.notice = Some("Unlock a selected layer before cutting.".into());
                cx.notify();
                return;
            }
            None
        };
        let binding = (item.clone(), *revision, board.active.clone());
        let generation = self.generation;
        let owner = self.owner.clone();
        self.busy = true;
        self.notice = Some("Checking saved layers…".into());
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let owner = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
            let library = owner.as_ref().ok_or(WorkSaveError::Rejected)?;
            let clip = library.prepare_canvas_layers(
                &binding.0, binding.1, &binding.2, &ids, transfer, clipboard.as_ref(),
            )?;
            Ok::<_, WorkSaveError>((binding, ids, clip))
        });
        cx.spawn(async move |this, cx| {
            let prepared = job.await;
            let _ = this.update(cx, |view, cx| {
                let work = &mut view.work;
                if work.generation != generation {
                    return;
                }
                work.busy = false;
                cx.notify();
                let ((item, revision, surface), ids, clip) = match prepared {
                    Ok(prepared) => prepared,
                    Err(WorkSaveError::Unknown) => {
                        work.fenced = true;
                        work.notice = Some("Reopen the workspace to confirm the last saved revision.".into());
                        return;
                    }
                    Err(_) => {
                        work.notice = Some("The saved artboard or one of its assets could not be verified. Review the project and copy the layers again.".into());
                        return;
                    }
                };
                let current = work.selected.as_ref().is_some_and(|(id, rev, doc)| {
                    id == &item && *rev == revision && doc.controls.boards.as_ref()
                        .is_some_and(|b| b.active == surface && clip.belongs_to(id))
                });
                if !current || work.has_unsaved() || work.fenced || work.objects.as_ref().is_none_or(|p| {
                    p.selected_layer_ids(&item, revision, &surface) != ids
                }) {
                    work.notice = Some("The layer selection changed. Select the layers again.".into());
                    return;
                }
                let (action, label) = match transfer {
                    LayerTransfer::Copy => {
                        let count = clip.count();
                        let noun = if count == 1 { "layer" } else { "layers" };
                        work.notice = Some(format!("Copied {count} {noun} to this project's clipboard."));
                        work.canvas_clipboard = Some(clip);
                        return;
                    }
                    LayerTransfer::Cut => {
                        // Only remove layers once the snapshot exists. Both paths
                        // skip locked layers and the deletion is one undo step.
                        work.canvas_clipboard = Some(clip);
                        (Action::Selected(SelectedLayers {
                            surface, ids, operation: SelectionAction::Delete,
                        }), "Selected unlocked layers cut")
                    }
                    LayerTransfer::Paste | LayerTransfer::Duplicate => {
                        let action = Action::Board { surface, change: BoardChange::Paste(clip) };
                        if work.selected.as_ref().is_none_or(|(_, _, doc)| !action.permitted(&doc.controls)) {
                            work.notice = Some("These layers would exceed the artboard or project limit.".into());
                            return;
                        }
                        let label = if transfer == LayerTransfer::Paste {
                            "Layers pasted"
                        } else {
                            "Selected layers duplicated"
                        };
                        (action, label)
                    }
                };
                work.apply_direct(
                    view.saved.inputs.work_package(), editing::DirectEdit::Manage(action), label, cx,
                );
            });
        }).detach();
    }
}
