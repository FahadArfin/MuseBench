impl OrdinaryStartupView {
    fn browse_project_shelf_files(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.section != Section::PromptShelf || !self.shelf.new_owner
            || !self.shelf.file_picker || self.shelf.unknown || self.shelf.edit.is_some()
            || self.shelf.selected != self.selected || self.saved.sidebar.active != self.selected
            || self.shelf.file_remove.is_some()
            || self.shelf.file_search.update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
        {
            return;
        }
        let Some(owner) = self.selected.clone() else { return };
        let Some(mut view) = self.shelf.current.take() else { return };
        let query = self.shelf.file_search.read(cx).value().to_string();
        self.shelf.file_page = false;
        self.shelf.status = "Checking project files…".into();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            let result = view.find_project_files(&query, offset, Instant::now() + Duration::from_secs(12));
            (view, result, query)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (view, result, query) = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.loading = false;
                if this.selected.as_ref() != Some(&owner) || this.saved.sidebar.active != this.selected
                    || this.shelf.selected != this.selected || !this.shelf.new_owner
                {
                    this.shelf.status = "The project changed. Refresh saved prompts.".into();
                    this.shelf.selected = None;
                    cx.notify();
                    return;
                }
                match result {
                    Ok(()) => {
                        this.shelf.file_page = this.shelf.file_picker
                            && this.shelf.file_search.read(cx).value().as_ref() == query.as_str();
                        this.shelf.status = "Choose a file to attach to the project draft.".into();
                        this.shelf.current = Some(view);
                    }
                    Err(ColdComposerError::Unsupported) => {
                        this.shelf.status = "Could not verify this file list. Check existing attachments and refresh saved prompts.".into();
                        this.shelf.current = Some(view);
                    }
                    Err(_) => {
                        this.shelf.status = "The project or draft changed. Refresh saved prompts.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn project_shelf_file_picker(
        &self, view: &OrdinarySavedShelf, disabled: bool, cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_2().child(
            Button::new("ordinary.saved.shelf-files-back").label("Back to project prompts")
                .on_activate(self.busy(), cx.listener(|this, _, _, cx| {
                    this.shelf.file_picker = false;
                    this.shelf.file_remove = None;
                    this.shelf.file_page = false;
                    this.shelf.status.clear();
                    cx.notify();
                })),
        );
        let Some(attached) = view.project_draft_files() else { return panel };
        panel = panel.child(format!("{} of 8 project files attached", attached.len()))
            .child("The 24,000-character limit includes file names and references.");
        if let Some((index, expected)) = &self.shelf.file_remove {
            let index = *index;
            let expected = expected.clone();
            return panel
                .child(format!("Detach {} from this draft? The project file will stay in place.", expected.path))
                .child(Button::new("ordinary.saved.shelf-files-confirm").label("Detach file")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                        this.open_saved_shelf(true, Some(ShelfChange::RemoveProjectFile {
                            index, expected: expected.clone(),
                        }), w, cx);
                    })))
                .child(Button::new("ordinary.saved.shelf-files-keep").label("Keep attached")
                    .on_activate(disabled, cx.listener(|this, _, _, cx| {
                        this.shelf.file_remove = None;
                        cx.notify();
                    })));
        }
        for (index, file) in attached.iter().enumerate() {
            let expected = file.clone();
            panel = panel.child(Button::new(("ordinary.saved.shelf-files-remove", index))
                .label(format!("Detach {}…", file.path))
                .on_activate(disabled, cx.listener(move |this, _, _, cx| {
                    if this.shelf.current.as_ref().and_then(|v| v.project_draft_files())
                        .and_then(|rows| rows.get(index)) == Some(&expected)
                    {
                        this.shelf.file_remove = Some((index, expected.clone()));
                        cx.notify();
                    }
                })));
        }
        if attached.len() == 8 { return panel; }
        panel = panel.child(Input::new(&self.shelf.file_search)
            .aria_label("Search project files for the new-chat draft").disabled(disabled))
            .child(Button::new("ordinary.saved.shelf-files-search").label("Find project files")
                .on_activate(disabled, cx.listener(|this, _, w, cx| {
                    this.browse_project_shelf_files(0, w, cx);
                })));
        if !self.shelf.file_page { return panel; }
        let Some((rows, offset, more)) = view.reviewed_project_files() else { return panel };
        if rows.is_empty() {
            panel = panel.child("No matching text files fit in this draft.");
        }
        for (index, file) in rows.iter().enumerate() {
            let expected = file.clone();
            panel = panel.child(Button::new(("ordinary.saved.shelf-files-attach", index))
                .label(format!("Attach {}", file.path))
                .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                    this.open_saved_shelf(true, Some(ShelfChange::AttachProjectFile {
                        index, expected: expected.clone(),
                    }), w, cx);
                })));
        }
        for (id, label, page) in [
            ("ordinary.saved.shelf-files-prev", "Previous files", offset.checked_sub(16)),
            ("ordinary.saved.shelf-files-next", "Next files", more.then_some(offset + 16)),
        ] {
            if let Some(page) = page {
                panel = panel.child(Button::new(id).label(label)
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                        this.browse_project_shelf_files(page, w, cx);
                    })));
            }
        }
        panel
    }
}
