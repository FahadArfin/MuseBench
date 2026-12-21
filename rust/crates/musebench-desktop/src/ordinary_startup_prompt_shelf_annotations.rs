// Browser targets stay passive. Only the comment is editable. Removing the
// entire annotation, including its requested styles, takes a separate review.
struct AnnotationEdit {
    index: usize,
    id: String,
    page: String,
    selector: String,
    excerpt: String,
    styles: String,
    other_units: usize,
    removing: bool,
}

impl OrdinaryStartupView {
    fn project_annotation_list(
        &self, view: &OrdinarySavedShelf, disabled: bool, cx: &mut Context<Self>,
    ) -> Div {
        let mut pane = div().flex().flex_col().gap_1().child("Browser annotations for this new chat");
        let Some(rows) = view.project_annotations() else {
            return pane.child("These browser annotations could not be verified.");
        };
        for (index, row) in rows.into_iter().enumerate() {
            let tag = row["target"]["tag"].as_str().unwrap_or_default();
            let selection = self.shelf.selected.clone();
            pane = pane.child(Button::new(("ordinary.shelf.annotation", index))
                .label(format!("Review annotation {} · <{tag}>", index + 1))
                .on_activate(disabled, cx.listener(move |v, _, w, cx| {
                    if v.section != Section::PromptShelf || v.closing || v.busy()
                        || selection.is_none() || v.selected != selection || v.shelf.selected != selection
                        || v.saved.sidebar.active != selection || !v.shelf.new_owner || v.shelf.unknown
                        || v.shelf.edit.is_some() || v.shelf.review.is_some()
                        || v.shelf.remove.is_some() || v.shelf.move_review.is_some()
                        || v.shelf.file_picker || v.shelf.image_remove.is_some()
                    { return; }
                    let Some(view) = v.shelf.current.as_ref().filter(|s| !s.staged) else { return };
                    let Some(rows) = view.project_annotations() else { return };
                    if rows.get(index) != Some(&row) { return; }
                    let Ok(serialized) = serde_json::to_string(&rows) else { return };
                    let other_units = serialized.encode_utf16().count()
                        .saturating_sub(row["note"].to_string().encode_utf16().count());
                    let Some(draft) = &view.draft else { return };
                    let mode = draft.mode.clone();
                    let original = row["note"].as_str().unwrap_or_default().to_owned();
                    let target = &row["target"];
                    let annotation = AnnotationEdit {
                        index,
                        other_units,
                        id: row["id"].as_str().unwrap_or_default().into(),
                        page: row["page"].as_str().unwrap_or_default().into(),
                        selector: target["selector"].as_str().unwrap_or_default().into(),
                        excerpt: target["text"].as_str().unwrap_or_default().into(),
                        styles: row["styleChanges"].as_object().into_iter().flatten()
                            .map(|(name, value)| format!("{name} = {}", value.as_str().unwrap_or_default()))
                            .collect::<Vec<_>>().join(" · "),
                        removing: false,
                    };
                    v.shelf.image_preview = None;
                    v.shelf.input.update(cx, |input, cx| {
                        input.set_value(original.clone(), w, cx);
                        input.focus(w, cx);
                    });
                    v.shelf.mode = mode.clone();
                    v.shelf.edit = Some(ShelfEdit {
                        annotation: Some(annotation), original, mode, slot: None, attachments: true,
                    });
                    cx.notify();
                })));
        }
        pane
    }

    fn annotation_editor(
        &self, edit: &ShelfEdit, annotation: &AnnotationEdit, disabled: bool, cx: &mut Context<Self>,
    ) -> Div {
        let index = annotation.index;
        let text = self.shelf.input.read(cx).value().to_string();
        let count = text.encode_utf16().count();
        let fits = count <= 4000 && serde_json::to_string(&text).is_ok_and(|encoded|
            annotation.other_units + encoded.encode_utf16().count() <= 20_000);
        let unchanged = text == edit.original;
        let invalid = !fits || text.contains('\0')
            || text.trim().is_empty() && annotation.styles.is_empty();
        let mut pane = div().flex().flex_col().gap_2()
            .child(format!("Browser annotation {} · New-chat draft", index + 1))
            .child(annotation.page.clone()).child(annotation.selector.clone());
        if !annotation.excerpt.is_empty() {
            pane = pane.child(format!("Selected text · {}", annotation.excerpt));
        }
        if !annotation.styles.is_empty() {
            pane = pane.child(format!("Requested styles · {}", annotation.styles));
        }
        if disabled && !self.busy() {
            pane = pane.child("Keep a copy of any edits before discarding and refreshing this draft.");
        }
        let removing = annotation.removing;
        if removing {
            pane = pane.child(edit.original.clone())
                .child("Remove this annotation and its style changes from the project draft?");
        } else {
            pane = pane.child(format!("Comment · {count} / 4,000"))
                .child(Textarea::new(&self.shelf.input).aria_label("Browser annotation comment")
                    .disabled(self.busy()));
            if !fits && count <= 4000 {
                pane = pane.child("Shorten the comment to fit the combined annotation limit of 20,000 UTF-16 units including metadata.");
            } else if invalid {
                pane = pane.child("Enter up to 4,000 UTF-16 units. A blank comment requires a style change.");
            }
        }
        let id = annotation.id.clone();
        pane.child(Button::new("ordinary.shelf.annotation.apply")
            .label(if removing { "Confirm removal" } else { "Save annotation" })
            .on_activate(disabled || !removing && (invalid || unchanged),
                cx.listener(move |v, _, w, cx| {
                    let note = (!removing).then(|| text.clone());
                    v.open_saved_shelf(true, Some(ShelfChange::ChangeProjectAnnotation {
                        index, id: id.clone(), note,
                    }), w, cx);
                })))
            .child(Button::new("ordinary.shelf.annotation.remove")
                .label(if removing { "Keep annotation" } else { "Remove annotation…" })
                .on_activate(disabled || !unchanged, cx.listener(move |v, _, w, cx| {
                    if v.busy() || v.shelf.dirty(w, cx) { return; }
                    if let Some(item) = v.shelf.edit.as_mut().and_then(|e| e.annotation.as_mut())
                        .filter(|a| a.index == index && a.removing == removing)
                    {
                        item.removing = !removing;
                        cx.notify();
                    }
                })))
            .child(Button::new("ordinary.shelf.annotation.close")
                .label(if unchanged { "Back to draft" } else { "Discard annotation edits" })
                .on_activate(self.busy(), cx.listener(|v, _, w, cx| {
                    if v.busy() || v.shelf.input.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) {
                        return;
                    }
                    if v.shelf.edit.as_ref().is_some_and(|edit| edit.annotation.is_some()) {
                        v.shelf.edit = None;
                        cx.notify();
                    }
                })))
    }
}
