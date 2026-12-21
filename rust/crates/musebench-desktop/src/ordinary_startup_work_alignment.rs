use super::*;
use musebench_core::work::creative_edit::controls::layout::{
    Alignment, LayerTransfer, SelectedLayers, SelectionAction,
};

#[path = "ordinary_startup_work_drawing.rs"]
mod drawing;

#[derive(Default)]
pub(super) struct Selection {
    binding: Option<(String, u64, String)>,
    ids: Vec<String>,
    paint: Option<drawing::Field>,
}
impl Selection {
    pub(super) fn selected_ids(&self, item: &str, revision: u64, surface: &str) -> Vec<String> {
        if self.matches(&(item.into(), revision, surface.into())) {
            self.ids.clone()
        } else {
            vec![]
        }
    }
    pub(super) fn pick(
        &mut self,
        item: &str,
        revision: u64,
        doc: &WorkDocumentRead,
        hit: Option<&str>,
        extend: bool,
    ) -> bool {
        self.sync(item, revision, doc);
        let Some(boards) = doc.controls.canvas() else {
            return false;
        };
        let Some(next) = boards.pick_selection(&self.ids, hit, extend) else {
            return false;
        };
        let changed = self.ids != next;
        if changed {
            self.paint = None;
        }
        self.ids = next;
        changed
    }
    /// Reconcile a selection against the current saved surface. This also handles
    /// same-revision marquee and keyboard selections beyond the visible page.
    pub(super) fn restore(
        &mut self,
        item: &str,
        revision: u64,
        doc: &WorkDocumentRead,
        ids: &[String],
    ) {
        self.sync(item, revision, doc);
        self.paint = None;
        self.ids.clear();
        let Some(boards) = doc.controls.canvas() else {
            return;
        };
        let mut available: std::collections::BTreeSet<_> =
            boards.hit_layers.iter().map(|n| &n.id).collect();
        for id in ids {
            if available.remove(id) {
                self.ids.push(id.clone());
            }
        }
    }

    pub(super) fn sync(&mut self, item: &str, revision: u64, doc: &WorkDocumentRead) {
        let binding = doc
            .controls
            .canvas()
            .map(|b| (item.to_owned(), revision, b.active.clone()));
        if self.binding != binding {
            self.paint = None;
            self.ids.clear();
            self.binding = binding;
        }
    }
    fn matches(&self, binding: &(String, u64, String)) -> bool {
        self.binding.as_ref() == Some(binding)
    }
}
fn current(work: &WorkBrowse, binding: &(String, u64, String)) -> bool {
    !work.busy
        && !work.fenced
        && work.selected.as_ref().is_some_and(|(id, rev, doc)| {
            id == &binding.0
                && rev == &binding.1
                && doc.controls.canvas().is_some_and(|b| b.active == binding.2)
        })
}
pub(super) fn controls(
    work: &WorkBrowse,
    doc: &WorkDocumentRead,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut body = div().flex().flex_col().gap_2();
    let (Some((item, revision, _)), Some(boards), Some(panel)) =
        (&work.selected, doc.controls.canvas(), &work.objects)
    else {
        return body;
    };
    let binding = (item.clone(), *revision, boards.active.clone());
    let ids = if panel.alignment.matches(&binding) {
        panel.alignment.ids.clone()
    } else {
        vec![]
    };
    let selected_ids: std::collections::BTreeSet<_> = ids.iter().collect();
    let locked = boards
        .alignment_nodes
        .iter()
        .filter(|(id, locked)| *locked && selected_ids.contains(id))
        .count();
    body = body.child(div().child(format!(
        "Layer selection · {} selected across pages · {} locked",
        ids.len(),
        locked
    )));
    let clip = work.canvas_clipboard.as_ref().filter(|clip| clip.belongs_to(item));
    let duplicate = SelectedLayers {
        surface: boards.active.clone(),
        ids: ids.clone(),
        operation: SelectionAction::Duplicate,
    };
    let mut transfers = div().flex().flex_wrap().gap_2();
    for (key, transfer, label, allowed) in [
        ("copy", LayerTransfer::Copy, "Copy selected layers", !ids.is_empty()),
        ("cut", LayerTransfer::Cut, "Cut unlocked layers", ids.len() > locked),
        ("paste", LayerTransfer::Paste, "Paste layers", clip.is_some_and(|c| c.fits(boards))),
        ("duplicate", LayerTransfer::Duplicate, "Duplicate selected layers", duplicate.permits(boards)),
    ] {
        let binding = binding.clone();
        let selected = ids.clone();
        transfers = transfers.child(
            Button::new(SharedString::from(format!("work.selection.{key}")))
                .label(label)
                .on_activate(
                    busy || !allowed,
                    cx.listener(move |view, _, _, cx| {
                        if current(&view.work, &binding) && view.work.objects.as_ref().is_some_and(|p| {
                            p.selected_layer_ids(&binding.0, binding.1, &binding.2) == selected
                        }) {
                            view.work.transfer_canvas_layers(transfer, cx);
                        }
                    }),
                ),
        );
    }
    if let Some(clip) = clip {
        let binding = binding.clone();
        transfers = transfers.child(
            Button::new("work.selection.clear-clipboard")
                .label(format!("Clear project clipboard ({})", clip.count()))
                .on_activate(busy, cx.listener(move |view, _, _, cx| {
                    if current(&view.work, &binding) {
                        view.work.canvas_clipboard = None;
                        view.work.notice = Some("Project clipboard cleared.".into());
                        cx.notify();
                    }
                })),
        );
    }
    body = body.child(transfers).child(div().child(
        "Ctrl+C, Ctrl+X and Ctrl+V use this project's clipboard. Paste on any artboard here. Closing the project clears it."
    ));
    body = body.child(drawing::controls(
        boards,
        &panel.alignment,
        &binding,
        &ids,
        busy,
        cx,
    ));
    body = body.child(div().child(
        "Drag an empty area to select layers. Shift adds to the selection. Hold Alt to bypass snapping. With the canvas focused, use Ctrl+A to select all visible unlocked layers, Ctrl+D to duplicate, Ctrl+G to group and Ctrl+Shift+G to ungroup."
    ));
    for layer in &doc.controls.layers {
        let id = layer.id.clone();
        let selected = selected_ids.contains(&id);
        let binding = binding.clone();
        body = body.child(
            Button::new(SharedString::from(format!("work.alignment.select.{id}")))
                .label(format!(
                    "{} for layer actions · {}{}",
                    if selected { "Deselect" } else { "Select" },
                    layer.label,
                    if layer.locked { " · locked" } else { "" }
                ))
                .on_activate(
                    busy,
                    cx.listener(move |this, _, _, cx| {
                        if !current(&this.work, &binding) {
                            return;
                        }
                        let Some((item, revision, doc)) = &this.work.selected else {
                            return;
                        };
                        if !doc
                            .controls
                            .layers
                            .iter()
                            .any(|layer| layer.id == id && layer.surface == binding.2)
                        {
                            return;
                        }
                        if let Some(panel) = &mut this.work.objects {
                            panel.alignment.sync(item, *revision, doc);
                            panel.alignment.paint = None;
                            if let Some(index) = panel.alignment.ids.iter().position(|v| v == &id) {
                                panel.alignment.ids.remove(index);
                            } else {
                                panel.alignment.ids.push(id.clone());
                            }
                        }
                        cx.notify();
                    }),
                ),
        );
    }
    let mut buttons = div().flex().flex_wrap().gap_2();
    for (mode, label) in [
        ("left", "Align left"),
        ("center", "Align center"),
        ("right", "Align right"),
        ("top", "Align top"),
        ("middle", "Align middle"),
        ("bottom", "Align bottom"),
        ("distribute-x", "Distribute horizontally"),
        ("distribute-y", "Distribute vertically"),
    ] {
        let action = Alignment {
            surface: boards.active.clone(),
            ids: ids.clone(),
            mode: mode.into(),
        };
        let allowed = action.permits(boards);
        let binding = binding.clone();
        buttons = buttons.child(
            Button::new(SharedString::from(format!("work.alignment.{mode}")))
                .label(label)
                .on_activate(
                    busy || !allowed,
                    cx.listener(move |this, _, _, cx| {
                        if !current(&this.work, &binding)
                            || this.work.objects.as_ref().is_none_or(|p| {
                                !p.alignment.matches(&binding) || p.alignment.ids != action.ids
                            })
                        {
                            return;
                        }
                        this.work.apply_direct(
                            this.saved.inputs.work_package(),
                            DirectEdit::Manage(Action::Align(action.clone())),
                            "Layer alignment saved",
                            cx,
                        );
                    }),
                ),
        );
    }
    let mut selection_buttons = div().flex().flex_wrap().gap_2();
    for (key, operation, label, done) in [
        (
            "group",
            SelectionAction::Group,
            "Group selected layers",
            "Selected layers grouped",
        ),
        (
            "ungroup",
            SelectionAction::Ungroup,
            "Ungroup selected layers",
            "Selected layers ungrouped",
        ),
        (
            "delete",
            SelectionAction::Delete,
            "Delete selected layers",
            "Selected layers deleted",
        ),
    ] {
        let action = SelectedLayers {
            surface: boards.active.clone(),
            ids: ids.clone(),
            operation,
        };
        let allowed = action.permits(boards);
        let binding = binding.clone();
        selection_buttons = selection_buttons.child(
            Button::new(SharedString::from(format!("work.selection.{key}")))
                .label(label)
                .on_activate(
                    busy || !allowed,
                    cx.listener(move |this, _, _, cx| {
                        if !current(&this.work, &binding)
                            || this.work.objects.as_ref().is_none_or(|p| {
                                !p.alignment.matches(&binding) || p.alignment.ids != action.ids
                            })
                        {
                            return;
                        }
                        this.work.apply_direct(
                            this.saved.inputs.work_package(),
                            DirectEdit::Manage(Action::Selected(action.clone())),
                            done,
                            cx,
                        );
                    }),
                ),
        );
    }
    let binding = binding.clone();
    body.child(buttons).child(div().child("Group, ungroup and delete leave locked layers unchanged. Duplicate creates unlocked copies, including selected locked layers.")).child(selection_buttons).child(
        Button::new("work.alignment.clear")
            .label("Clear layer selection")
            .on_activate(
                busy || ids.is_empty(),
                cx.listener(move |this, _, _, cx| {
                    if current(&this.work, &binding) {
                        if let Some(panel) = &mut this.work.objects {
                            panel.alignment.paint = None;
                            panel.alignment.ids.clear();
                        }
                    }
                    cx.notify();
                }),
            ),
    )
}
